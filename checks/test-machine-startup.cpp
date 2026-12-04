// Exercise the actual XML and ACL check against Windows, without registering a task.
#include "../setup/startup.cpp"
#include <cstdio>

int main() {
    auto sid = userSid(), dir = installDir();
    bool valid = accountSid(sid.c_str());
    auto location = CheckLocation(0);
    if (!valid || accountSid(L"S-1-5-18") || location) {
        std::printf("Interactive user SID valid=%d, Program Files check=%u\n", valid, location); return 1;
    }
    Scheduler scheduler;
    HRESULT hr = scheduler.connect();
    if (FAILED(hr)) { std::printf("Scheduler connection: %08lx\n", hr); return 2; }
    ComPtr<ITaskService> service;
    hr = CoCreateInstance(CLSID_TaskScheduler, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&service));
    VARIANT empty{};
    if (SUCCEEDED(hr)) hr = service->Connect(empty, empty, empty, empty);
    ComPtr<ITaskDefinition> definition;
    if (SUCCEEDED(hr)) hr = service->NewTask(0, &definition);
    if (SUCCEEDED(hr)) hr = definition->put_XmlText(Bstr(taskXml(dir, sid.c_str())));
    if (FAILED(hr)) { std::printf("Task XML: %08lx\n", hr); return 3; }
    ComPtr<IPrincipal> principal;
    ComPtr<IActionCollection> actions;
    ComPtr<IAction> action;
    ComPtr<IExecAction> exec;
    ComPtr<ITriggerCollection> triggers;
    ComPtr<ITrigger> trigger;
    ComPtr<ILogonTrigger> logon;
    TASK_RUNLEVEL_TYPE level{};
    TASK_LOGON_TYPE kind{};
    BSTR path = nullptr, args = nullptr, user = nullptr;
    long count;
    if (FAILED(definition->get_Principal(&principal)) || FAILED(principal->get_RunLevel(&level)) ||
        level != TASK_RUNLEVEL_HIGHEST || FAILED(principal->get_LogonType(&kind)) ||
        kind != TASK_LOGON_INTERACTIVE_TOKEN || FAILED(definition->get_Actions(&actions)) ||
        FAILED(actions->get_Count(&count)) || count != 1 || FAILED(actions->get_Item(1,&action)) ||
        FAILED(action.As(&exec)) || FAILED(exec->get_Path(&path)) || FAILED(exec->get_Arguments(&args)) ||
        !path || dir + L"\\ScreenLink.exe" != path || !args || wcscmp(args,L"--admin-tray") ||
        FAILED(definition->get_Triggers(&triggers)) || FAILED(triggers->get_Count(&count)) ||
        count != 1 || FAILED(triggers->get_Item(1,&trigger)) || FAILED(trigger.As(&logon)) ||
        FAILED(logon->get_UserId(&user)) || !user) {
        std::printf("Task readback: level=%d logon=%d has_path=%d has_args=%d has_user=%d\n",
                    int(level), int(kind), path != nullptr, args != nullptr, user != nullptr); return 4;
    }
    if (sid != user) {
        // The scheduler may display the canonical input SID as an unqualified
        // name. Reverse lookup by SID avoids collisions with the machine name.
        PSID binary = nullptr;
        DWORD size = 256, n = 256;
        wchar_t account[256], domain[256];
        SID_NAME_USE type;
        if (!ConvertStringSidToSidW(sid.c_str(), &binary) ||
            !LookupAccountSidW(nullptr, binary, account, &size, domain, &n, &type)) return 5;
        LocalFree(binary);
        if (_wcsicmp(user, account) && _wcsicmp(user, (wstring(domain) + L"\\" + account).c_str())) return 5;
    }
    ComPtr<IRegisteredTask> unused;
    Bstr identity(sid);
    VARIANT principalId{}; principalId.vt = VT_BSTR; principalId.bstrVal = identity.value;
    hr = scheduler.root->RegisterTask(Bstr(taskName), Bstr(taskXml(dir, sid.c_str())), TASK_VALIDATE_ONLY,
                                      principalId, empty, TASK_LOGON_INTERACTIVE_TOKEN, empty, &unused);
    if (FAILED(hr)) { std::printf("Validation-only registration: %08lx\n", hr); return 6; }
    SysFreeString(path); SysFreeString(args); SysFreeString(user);
    std::puts("Windows parsed the interactive user logon trigger, highest run level and fixed tray action. Program Files ACL check passed.");
    return 0;
}
