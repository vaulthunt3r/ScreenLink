// Machine MSI actions and the settings bridge in the installed copy.
// No executable, command line or working directory is accepted from the caller.
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <msi.h>
#include <msiquery.h>
#include <shlobj.h>
#include <shellapi.h>
#include <sddl.h>
#include <aclapi.h>
#include <taskschd.h>
#include <winsafer.h>
#include <wrl/client.h>
#include <string>
#include <vector>

using Microsoft::WRL::ComPtr;
using std::wstring;
constexpr wchar_t taskName[] = L"ScreenLink - Administrator sign-in";
constexpr wchar_t marker[] = L"SOFTWARE\\ScreenLink\\Machine";
#define ENTRY extern "C" __declspec(dllexport)

struct Bstr {
    BSTR value;
    explicit Bstr(const wstring &s) : value(SysAllocString(s.c_str())) {}
    ~Bstr() { SysFreeString(value); }
    operator BSTR() const { return value; }
};

static wstring installDir() {
    PWSTR path = nullptr;
    if (FAILED(SHGetKnownFolderPath(FOLDERID_ProgramFilesX64, 0, nullptr, &path))) return {};
    wstring result(path);
    CoTaskMemFree(path);
    return result + L"\\ScreenLink";
}

static bool regular(const wstring &path, bool directory) {
    DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && !(attrs & FILE_ATTRIBUTE_REPARSE_POINT) &&
           bool(attrs & FILE_ATTRIBUTE_DIRECTORY) == directory;
}

static bool privilegedSid(PSID sid) {
    if (IsWellKnownSid(sid, WinBuiltinAdministratorsSid) || IsWellKnownSid(sid, WinLocalSystemSid))
        return true;
    PSID installer = nullptr;
    // NT SERVICE\TrustedInstaller (owner of Program Files on supported Windows installations).
    if (!ConvertStringSidToSidW(L"S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464", &installer))
        return false;
    bool matches = EqualSid(sid, installer);
    LocalFree(installer);
    return matches;
}

static bool protectedObject(const wstring &path, bool directory) {
    if (!regular(path, directory)) return false;
    PSID owner = nullptr;
    PACL acl = nullptr;
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (GetNamedSecurityInfoW(path.c_str(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &owner, nullptr, &acl, nullptr, &descriptor) != ERROR_SUCCESS) return false;
    bool ok = owner && privilegedSid(owner) && acl;
    constexpr DWORD writes = GENERIC_ALL | GENERIC_WRITE | DELETE | WRITE_DAC | WRITE_OWNER |
        FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_WRITE_EA | FILE_WRITE_ATTRIBUTES | FILE_DELETE_CHILD;
    for (DWORD i = 0; ok && i < acl->AceCount; ++i) {
        void *raw = nullptr;
        if (!GetAce(acl, i, &raw)) { ok = false; break; }
        auto header = static_cast<ACE_HEADER*>(raw);
        if ((header->AceFlags & INHERIT_ONLY_ACE) || header->AceType == ACCESS_DENIED_ACE_TYPE) continue;
        if (header->AceType != ACCESS_ALLOWED_ACE_TYPE) { ok = false; break; }
        auto ace = static_cast<ACCESS_ALLOWED_ACE*>(raw);
        if ((ace->Mask & writes) && !privilegedSid(&ace->SidStart)) ok = false;
    }
    LocalFree(descriptor);
    return ok;
}

ENTRY UINT WINAPI CheckLocation(MSIHANDLE) {
    const auto dir = installDir();
    if (dir.empty() || !protectedObject(dir.substr(0, dir.find_last_of(L'\\')), true))
        return ERROR_INSTALL_FAILURE;
    if (GetFileAttributesW(dir.c_str()) == INVALID_FILE_ATTRIBUTES)
        return GetLastError() == ERROR_FILE_NOT_FOUND ? ERROR_SUCCESS : ERROR_INSTALL_FAILURE;
    return protectedObject(dir, true) ? ERROR_SUCCESS : ERROR_INSTALL_FAILURE;
}

static bool accountSid(const wchar_t *text) {
    PSID sid = nullptr;
    if (!ConvertStringSidToSidW(text, &sid)) return false;
    wchar_t user[256], domain[256];
    DWORD n = 256, d = 256;
    SID_NAME_USE type;
    bool ok = LookupAccountSidW(nullptr, sid, user, &n, domain, &d, &type) && type == SidTypeUser &&
        !IsWellKnownSid(sid, WinLocalSystemSid) && !IsWellKnownSid(sid, WinLocalServiceSid) &&
        !IsWellKnownSid(sid, WinNetworkServiceSid);
    LPWSTR canonical = nullptr;
    ok = ok && ConvertSidToStringSidW(sid, &canonical) && wcscmp(text, canonical) == 0;
    LocalFree(canonical);
    LocalFree(sid);
    return ok;
}

static bool effectiveToken(HANDLE *token) {
    if (OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, token)) return true;
    return GetLastError() == ERROR_NO_TOKEN && OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, token);
}

static wstring userSid() {
    HANDLE token;
    if (!effectiveToken(&token)) return {};
    DWORD size = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &size);
    std::vector<BYTE> buf(size);
    LPWSTR text = nullptr;
    if (GetTokenInformation(token, TokenUser, buf.data(), size, &size))
        ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER*>(buf.data())->User.Sid, &text);
    CloseHandle(token);
    wstring sid = text ? text : L"";
    LocalFree(text);
    return sid;
}

static wstring registryString(const wchar_t *name) {
    wchar_t value[256] = {};
    DWORD bytes = sizeof(value);
    if (RegGetValueW(HKEY_LOCAL_MACHINE, marker, name, RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
                     nullptr, value, &bytes) != ERROR_SUCCESS) return {};
    return value;
}

struct Scheduler {
    HRESULT init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    ComPtr<ITaskFolder> root;
    ~Scheduler() { root.Reset(); if (SUCCEEDED(init)) CoUninitialize(); }
    HRESULT connect() {
        if (FAILED(init) && init != RPC_E_CHANGED_MODE) return init;
        ComPtr<ITaskService> service;
        HRESULT hr = CoCreateInstance(CLSID_TaskScheduler, nullptr, CLSCTX_INPROC_SERVER,
                                      IID_PPV_ARGS(&service));
        VARIANT empty{};
        if (SUCCEEDED(hr)) hr = service->Connect(empty, empty, empty, empty);
        if (SUCCEEDED(hr)) hr = service->GetFolder(Bstr(L"\\"), &root);
        return hr;
    }
};

static wstring xmlText(const wstring &value) {
    wstring result;
    for (auto c : value) {
        if (c == L'&') result += L"&amp;";
        else if (c == L'<') result += L"&lt;";
        else if (c == L'>') result += L"&gt;";
        else result += c;
    }
    return result;
}

static wstring taskXml(const wstring &dir, const wchar_t *sid) {
    wstring user(sid), folder = xmlText(dir);
    return L"<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">"
        L"<Triggers><LogonTrigger><UserId>" + user + L"</UserId></LogonTrigger></Triggers>"
        L"<Principals><Principal id=\"User\"><UserId>" + user + L"</UserId><LogonType>InteractiveToken</LogonType>"
        L"<RunLevel>HighestAvailable</RunLevel></Principal></Principals>"
        L"<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"
        L"<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"
        L"<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"
        L"<ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>"
        L"<Actions Context=\"User\"><Exec><Command>" + folder + L"\\ScreenLink.exe</Command>"
        L"<Arguments>--admin-tray</Arguments><WorkingDirectory>" + folder +
        L"</WorkingDirectory></Exec></Actions></Task>";
}

static HRESULT configure(bool enable, const wchar_t *sid) {
    if (enable && !accountSid(sid)) return E_INVALIDARG;
    Scheduler scheduler;
    HRESULT hr = scheduler.connect();
    if (FAILED(hr)) return hr;
    Bstr name(taskName);
    if (!enable) {
        hr = scheduler.root->DeleteTask(name, 0);
        return hr == HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND) ? S_OK : hr;
    }
    wstring dir = installDir();
    if (dir.empty() || !protectedObject(dir.substr(0, dir.find_last_of(L'\\')), true) ||
        !protectedObject(dir, true) || !protectedObject(dir + L"\\ScreenLink.exe", false) ||
        !protectedObject(dir + L"\\ScreenLink.Startup.dll", false)) return E_ACCESSDENIED;
    wstring user(sid), xml = taskXml(dir, sid);
    Bstr descriptor(L"O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;GRGX;;;" + user + L")");
    Bstr identity(user);
    VARIANT principal{}, security{}, empty{};
    principal.vt = security.vt = VT_BSTR;
    principal.bstrVal = identity.value;
    security.bstrVal = descriptor.value;
    ComPtr<IRegisteredTask> registered;
    return scheduler.root->RegisterTask(name, Bstr(xml), TASK_CREATE_OR_UPDATE | TASK_DONT_ADD_PRINCIPAL_ACE,
        principal, empty, TASK_LOGON_INTERACTIVE_TOKEN, security, &registered);
}

static UINT action(MSIHANDLE install, bool enable) {
    wchar_t sid[192] = {};
    DWORD size = ARRAYSIZE(sid);
    UINT rc = MsiGetPropertyW(install, L"CustomActionData", sid, &size);
    HRESULT hr = rc == ERROR_SUCCESS ? configure(enable, sid) : HRESULT_FROM_WIN32(rc);
    if (SUCCEEDED(hr)) return ERROR_SUCCESS;
    MSIHANDLE msg = MsiCreateRecord(1);
    MsiRecordSetStringW(msg, 0, L"ScreenLink: Task Scheduler error [1]");
    MsiRecordSetInteger(msg, 1, hr);
    MsiProcessMessage(install, INSTALLMESSAGE_ERROR, msg);
    MsiCloseHandle(msg);
    return ERROR_INSTALL_FAILURE;
}
ENTRY UINT WINAPI InstallTask(MSIHANDLE install) { return action(install, true); }
ENTRY UINT WINAPI RemoveTask(MSIHANDLE install) { return action(install, false); }

// Full/split administrator accounts only. Over-the-shoulder credentials must
// never configure an elevated interactive task for a standard user.
static bool administrator() {
    HANDLE token;
    if (!effectiveToken(&token)) return false;
    TOKEN_ELEVATION_TYPE type{};
    DWORD n;
    bool split = GetTokenInformation(token, TokenElevationType, &type, sizeof(type), &n) &&
                 type != TokenElevationTypeDefault;
    CloseHandle(token);
    return split || IsUserAnAdmin();
}
ENTRY UINT WINAPI CheckAdmin(MSIHANDLE install) {
    wchar_t sid[192]{};
    DWORD count = ARRAYSIZE(sid);
    if (MsiGetPropertyW(install, L"UserSID", sid, &count) == ERROR_SUCCESS &&
        administrator() && userSid() == sid)
        MsiSetPropertyW(install, L"CanChooseAdmin", L"1");
    return ERROR_SUCCESS;
}

ENTRY UINT WINAPI StartInTray(MSIHANDLE) {
    if (registryString(L"Owner") != userSid()) return ERROR_INSTALL_FAILURE;
    Scheduler scheduler;
    ComPtr<IRegisteredTask> task;
    ComPtr<IRunningTask> running;
    VARIANT empty{};
    if (FAILED(scheduler.connect()) || FAILED(scheduler.root->GetTask(Bstr(taskName), &task)) ||
        FAILED(task->Run(empty, &running))) return ERROR_INSTALL_FAILURE;
    return ERROR_SUCCESS;
}

// -1 unavailable, 0 unchecked, 1 active, 2 owned but missing/disabled. The HKLM marker is maintained in
// the same MSI transaction as the task. Another user's choice is read-only.
ENTRY int WINAPI AdminState() {
    if (!administrator() || registryString(L"Product").empty()) return -1;
    auto owner = registryString(L"Owner");
    if (owner.empty()) return 0;
    if (owner != userSid()) return -1;
    Scheduler scheduler;
    ComPtr<IRegisteredTask> task;
    VARIANT_BOOL enabled = VARIANT_FALSE;
    return SUCCEEDED(scheduler.connect()) && SUCCEEDED(scheduler.root->GetTask(Bstr(taskName), &task)) &&
           SUCCEEDED(task->get_Enabled(&enabled)) && enabled ? 1 : 2;
}

ENTRY DWORD WINAPI ChangeStartup(BOOL enable, HWND parent) {
    int state = AdminState();
    if (state < 0) return ERROR_ACCESS_DENIED;
    if (state == !!enable) return ERROR_SUCCESS;
    wstring product = registryString(L"Product");
    GUID parsed;
    if (product.size() != 38 || FAILED(CLSIDFromString(product.c_str(), &parsed))) return ERROR_INVALID_DATA;
    wchar_t sys[MAX_PATH]{};
    if (!GetSystemDirectoryW(sys, ARRAYSIZE(sys))) return GetLastError();
    wstring exe = wstring(sys) + L"\\msiexec.exe";
    wstring args = L"/i " + product + (enable ? L" ADDLOCAL=AdminLogin" : L" REMOVE=AdminLogin") +
                   L" MSIRESTARTMANAGERCONTROL=Disable /passive /norestart";
    SHELLEXECUTEINFOW info{sizeof(info)};
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.hwnd = parent;
    info.lpVerb = L"runas";
    info.lpFile = exe.c_str();
    info.lpParameters = args.c_str();
    info.lpDirectory = sys;
    info.nShow = SW_SHOWNORMAL;
    if (!ShellExecuteExW(&info)) return GetLastError();
    DWORD code = ERROR_INSTALL_FAILURE;
    WaitForSingleObject(info.hProcess, INFINITE);
    GetExitCodeProcess(info.hProcess, &code);
    CloseHandle(info.hProcess);
    return code;
}

// Allocate one protected preferences/identity directory per Windows account.
// Only the machine copy can enter this mode. A writable portable directory
// must never become either the task's action or its state directory.
ENTRY DWORD WINAPI ProtectedProfile(wchar_t *output, DWORD capacity) {
    if (!IsUserAnAdmin()) return ERROR_ELEVATION_REQUIRED;
    auto dir = installDir(), sid = userSid();
    if (dir.empty() || !accountSid(sid.c_str()) || !regular(dir, true)) return ERROR_BAD_PATHNAME;
    wstring path = dir + L"\\Profiles";
    PSECURITY_DESCRIPTOR sd = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
        L"O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)", SDDL_REVISION_1, &sd, nullptr))
        return GetLastError();
    SECURITY_ATTRIBUTES security{sizeof(security), sd, FALSE};
    DWORD code = ERROR_SUCCESS;
    for (int i = 0; i < 2; ++i) {
        if (i) path += L"\\" + sid;
        if (!CreateDirectoryW(path.c_str(), &security) && GetLastError() != ERROR_ALREADY_EXISTS) {
            code = GetLastError(); break;
        }
        if (!protectedObject(path, true)) { code = ERROR_ACCESS_DENIED; break; }
    }
    LocalFree(sd);
    if (code) return code;
    if (path.size() >= capacity) return ERROR_INSUFFICIENT_BUFFER;
    wcscpy_s(output, capacity, path.c_str());
    return ERROR_SUCCESS;
}

// Called on each dedicated clipboard worker. Impersonation lasts until the
// worker exits, including error paths and destruction of its temporary files.
ENTRY DWORD WINAPI LimitClipboard() {
    // A UAC-linked token can be identification-only: installing it on a thread
    // appears to succeed but the thread cannot open even its own user files.
    // Restrict our own identity to normal-user rights before creating the
    // impersonation token. No access token is borrowed from another process.
    SAFER_LEVEL_HANDLE level = nullptr;
    if (!SaferCreateLevel(SAFER_SCOPEID_MACHINE, SAFER_LEVELID_NORMALUSER, SAFER_LEVEL_OPEN,
            &level, nullptr)) return GetLastError();
    HANDLE limited = nullptr, worker = nullptr;
    DWORD result = ERROR_SUCCESS;
    if (!SaferComputeTokenFromLevel(level, nullptr, &limited, 0, nullptr)) result = GetLastError();
    SaferCloseLevel(level);
    if (result != ERROR_SUCCESS) return result;
    if (!DuplicateTokenEx(limited, TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_ADJUST_DEFAULT,
            nullptr, SecurityImpersonation, TokenImpersonation, &worker)) result = GetLastError();
    CloseHandle(limited);
    if (result != ERROR_SUCCESS) return result;

    BYTE medium[SECURITY_MAX_SID_SIZE], admins[SECURITY_MAX_SID_SIZE];
    DWORD size = sizeof(medium);
    TOKEN_MANDATORY_LABEL label{};
    label.Label = {medium, SE_GROUP_INTEGRITY};
    if (!CreateWellKnownSid(WinMediumLabelSid, nullptr, medium, &size) ||
        !SetTokenInformation(worker, TokenIntegrityLevel, &label, sizeof(label) + size))
        result = GetLastError();
    size = sizeof(admins);
    BOOL isAdmin = TRUE;
    if (result == ERROR_SUCCESS) {
        if (!CreateWellKnownSid(WinBuiltinAdministratorsSid, nullptr, admins, &size) ||
            !CheckTokenMembership(worker, admins, &isAdmin)) result = GetLastError();
        else if (isAdmin) result = ERROR_ACCESS_DENIED;
        else if (!SetThreadToken(nullptr, worker)) result = GetLastError();
    }
    CloseHandle(worker);
    return result;
}
