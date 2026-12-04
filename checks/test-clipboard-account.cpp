// Exercise the clipboard worker's account without opening the clipboard.
// Exit codes are Windows errors. No files, settings or scheduled tasks are changed.
#include "../setup/startup.cpp"

int wmain(int argc, wchar_t **argv) {
    if (!IsUserAnAdmin()) return ERROR_ELEVATION_REQUIRED;
    wchar_t path[MAX_PATH]{};
    auto limit = LimitClipboard;
    if (argc == 2 && wcscmp(argv[1], L"--installed") == 0) {
        if (FAILED(SHGetFolderPathW(nullptr, CSIDL_PROGRAM_FILES, nullptr, 0, path))) return ERROR_PATH_NOT_FOUND;
        auto dll = std::wstring(path) + L"\\ScreenLink\\ScreenLink.Startup.dll";
        HMODULE module = LoadLibraryExW(dll.c_str(), nullptr, LOAD_WITH_ALTERED_SEARCH_PATH);
        if (!module) return GetLastError();
        limit = reinterpret_cast<DWORD (WINAPI*)()>(GetProcAddress(module, "LimitClipboard"));
        if (!limit) return ERROR_PROC_NOT_FOUND;
    }
    if (DWORD code = limit()) return code;
    HANDLE threadToken = nullptr;
    if (!OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &threadToken)) return GetLastError();
    SECURITY_IMPERSONATION_LEVEL level{};
    DWORD bytes = 0;
    if (!GetTokenInformation(threadToken, TokenImpersonationLevel, &level, sizeof(level), &bytes)) return GetLastError();
    if (level < SecurityImpersonation) return ERROR_BAD_IMPERSONATION_LEVEL;
    CloseHandle(threadToken);
    if (IsUserAnAdmin()) return ERROR_PRIVILEGE_NOT_HELD;
    if (FAILED(SHGetFolderPathW(nullptr, CSIDL_LOCAL_APPDATA, nullptr, 0, path))) return ERROR_PATH_NOT_FOUND;
    // Request the same right as creating a transfer directory. Never create one.
    HANDLE dir = CreateFileW(path, FILE_ADD_SUBDIRECTORY | FILE_LIST_DIRECTORY,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS, nullptr);
    if (dir == INVALID_HANDLE_VALUE) return GetLastError();
    CloseHandle(dir);
    return ERROR_SUCCESS;
}
