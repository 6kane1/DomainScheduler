// 2.1.0-test52 (dock audit 16): tray clicks for programs running as administrator. Windows drops the unelevated
// Domain Dock's messages to elevated windows (UIPI), so the dock asks Toolbox (elevated) to pass a click on. Before, the
// request came as WM_COPYDATA with a window handle the caller chose: any program could make Toolbox post to elevated
// windows. Now it is a named pipe: Toolbox asks Windows which process is on the other end and serves only the installed
// %ProgramFiles%\Domain OS\DomainDock.exe, and only a tray-click notification (the program's own callback message,
// WM_USER..0xBFFF, with a mouse / select / popup event), nothing else. The pipe is open to this user at medium
// integrity (the dock is unelevated) and to administrators.
#include <windows.h>
#include <sddl.h>

#include <string>

namespace {
struct Req { UINT64 hwnd; UINT msg; UINT64 wp; INT64 lp; };

bool FromDock(HANDLE pipe)
{
	ULONG pid = 0;
	if (!GetNamedPipeClientProcessId(pipe, &pid)) return false;
	wchar_t path[MAX_PATH] = L"", want[MAX_PATH] = L"";
	DWORD n = MAX_PATH;
	bool ok = false;
	if (HANDLE p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid))
	{
		if (QueryFullProcessImageNameW(p, 0, path, &n))
		{
			ExpandEnvironmentStringsW(L"%ProgramFiles%\\Domain OS\\DomainDock.exe", want, MAX_PATH);
			ok = _wcsicmp(path, want) == 0;
		}
		CloseHandle(p);
	}
	return ok;
}

bool Click(UINT what)
{
	return what == WM_MOUSEMOVE || what == WM_LBUTTONDOWN || what == WM_LBUTTONUP || what == WM_LBUTTONDBLCLK || what == WM_RBUTTONDOWN || what == WM_RBUTTONUP ||
	       what == WM_MBUTTONDOWN || what == WM_MBUTTONUP || what == WM_CONTEXTMENU || (what >= WM_USER && what <= WM_USER + 7);   // NIN_SELECT .. NIN_POPUPCLOSE
}

std::wstring UserSid()
{
	std::wstring out;
	HANDLE t = nullptr;
	if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t))
	{
		BYTE buf[256];
		DWORD n = 0;
		if (GetTokenInformation(t, TokenUser, buf, sizeof buf, &n))
		{
			wchar_t* s = nullptr;
			if (ConvertSidToStringSidW(((TOKEN_USER*)buf)->User.Sid, &s)) { out = s; LocalFree(s); }
		}
		CloseHandle(t);
	}
	return out;
}

DWORD WINAPI Serve(void*)
{
	std::wstring sddl = L"D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;" + UserSid() + L")S:(ML;;NW;;;ME)";
	SECURITY_ATTRIBUTES sa{ sizeof sa, nullptr, FALSE };
	ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sa.lpSecurityDescriptor, nullptr);
	for (;;)
	{
		HANDLE pipe = CreateNamedPipeW(L"\\\\.\\pipe\\DomainOS.TrayRelay", PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
		                               1, 16, sizeof(Req), 0, sa.lpSecurityDescriptor ? &sa : nullptr);
		if (pipe == INVALID_HANDLE_VALUE) { Sleep(5000); continue; }
		if (ConnectNamedPipe(pipe, nullptr) || GetLastError() == ERROR_PIPE_CONNECTED)
		{
			Req r{};
			DWORD got = 0;
			BYTE res = 0;
			if (ReadFile(pipe, &r, sizeof r, &got, nullptr) && got == sizeof r && FromDock(pipe))
			{
				// 2.1.0-test57: one more request of the dock, only through this pipe (the caller is checked to be the
				// installed dock): restart into BIOS / UEFI (hwnd 0, msg 0x0B105, "BIOS"), which needs administrator rights
				if (r.hwnd == 0 && r.msg == 0xB105 && r.wp == 0x42494F53)
				{
					ShellExecuteW(nullptr, L"open", L"shutdown.exe", L"/r /fw /t 0", nullptr, SW_HIDE);
					res = 1;
				}
				HWND target = (HWND)(ULONG_PTR)r.hwnd;
				bool v4 = HIWORD((LPARAM)r.lp) != 0 || r.wp > 0xFFFF;
				UINT what = v4 ? LOWORD((LPARAM)r.lp) : (UINT)r.lp;
				if (Click(what) && r.msg >= WM_USER && r.msg <= 0xBFFF && IsWindow(target))
				{
					DWORD tp = 0;
					GetWindowThreadProcessId(target, &tp);
					AllowSetForegroundWindow(tp);
					res = PostMessageW(target, r.msg, (WPARAM)r.wp, (LPARAM)r.lp) ? 1 : 0;
				}
			}
			DWORD put = 0;
			WriteFile(pipe, &res, 1, &put, nullptr);
			FlushFileBuffers(pipe);
		}
		DisconnectNamedPipe(pipe);
		CloseHandle(pipe);
	}
}
} // namespace

void StartTrayRelay()
{
	if (HANDLE t = CreateThread(nullptr, 0, Serve, nullptr, 0, nullptr)) CloseHandle(t);
}
