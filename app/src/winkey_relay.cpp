// 2.1.0-test43: the Windows key over windows that run as administrator. Windows does not show keys typed into an
// elevated window to the keyboard hook of an unelevated program, so Domain Dock (unelevated on purpose: programs it
// starts must not be elevated) never saw Win when Toolbox, GearUP, Task Manager or an elevated game was in front, and
// Windows opened its own Start menu (owner: "rarely, but Start still comes up on Win"). Toolbox runs elevated and is
// always running, so it watches the Windows key ONLY while an elevated window is in front and the dock has the key
// turned on: a lone press is kept from Windows (a neutral key 0xE8, then the release, so Windows sees "Win + another
// key") and the dock is asked to open its Start. Win+<key> shortcuts pass untouched. The hook runs on its own thread
// and returns in microseconds; everything else passes on at once. Owner: main.cpp (StartWinKeyRelay).
#include <windows.h>
#include <shlobj.h>

#include <string>

namespace {
constexpr ULONG_PTR kMark = 0x444F4B31;   // the dock's mark (dock/src/dock.h DOCK_INPUT_MARK): our own keys
HHOOK g_hook = nullptr;
bool g_down = false, g_combo = false, g_active = false;
bool g_fDown = false, g_fCombo = false, g_fInj = false;   // the remapped Windows key (F24) is held
int g_fMode = 0;
void SendWin(bool down)
{
	INPUT in{};
	in.type = INPUT_KEYBOARD;
	in.ki.wVk = VK_LWIN;
	in.ki.dwFlags = KEYEVENTF_EXTENDEDKEY | (down ? 0 : KEYEVENTF_KEYUP);
	in.ki.dwExtraInfo = 0x444F4B31;   // kMark (declared above in this namespace)
	SendInput(1, &in, sizeof(INPUT));
}
UINT g_relayMsg = 0;
DWORD g_lastPid = 0;
bool g_lastElevated = false;

bool PidElevated(DWORD pid)
{
	if (pid == g_lastPid) return g_lastElevated;
	bool el = false;
	if (HANDLE p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid))
	{
		HANDLE t = nullptr;
		if (OpenProcessToken(p, TOKEN_QUERY, &t))
		{
			TOKEN_ELEVATION e{};
			DWORD n = 0;
			if (GetTokenInformation(t, TokenElevation, &e, sizeof e, &n)) el = e.TokenIsElevated != 0;
			CloseHandle(t);
		}
		CloseHandle(p);
	}
	g_lastPid = pid;
	g_lastElevated = el;
	return el;
}

bool RemoteProcess(DWORD pid)   // Remote Desktop, Hyper-V, VMware, VirtualBox, Parsec, AnyDesk, TeamViewer, RustDesk
{
	wchar_t path[MAX_PATH] = L"";
	DWORD n = MAX_PATH;
	bool r = false;
	if (HANDLE p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid))
	{
		if (QueryFullProcessImageNameW(p, 0, path, &n))
		{
			const wchar_t* f = wcsrchr(path, L'\\');
			f = f ? f + 1 : path;
			for (const wchar_t* x : { L"mstsc.exe", L"msrdc.exe", L"vmconnect.exe", L"vmware.exe", L"vmware-vmx.exe", L"virtualboxvm.exe", L"parsecd.exe", L"anydesk.exe", L"teamviewer.exe", L"rustdesk.exe" })
				if (!_wcsicmp(f, x)) r = true;
		}
		CloseHandle(p);
	}
	return r;
}

bool DockWantsKey(HWND dock)
{
	if (!dock) return false;
	wchar_t* ad = nullptr;
	std::wstring ini;
	if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_RoamingAppData, 0, nullptr, &ad))) { ini = std::wstring(ad) + L"\\Domain OS\\Dock\\settings.ini"; CoTaskMemFree(ad); }
	return ini.empty() || GetPrivateProfileIntW(L"dock", L"WindowsKeyOpensMenu", 1, ini.c_str()) != 0;
}

LRESULT CALLBACK Proc(int code, WPARAM wp, LPARAM lp)
{
	if (code == HC_ACTION)
	{
		auto* k = (KBDLLHOOKSTRUCT*)lp;
		// every key but our own marked ones (an on-screen keyboard or keyboard software sends Win too)
		if (k->dwExtraInfo != kMark && !(k->vkCode == 0xE8 && (k->flags & LLKHF_INJECTED)))
		{
			// Ctrl+Esc is Windows' other Start key: over an elevated window the dock's Start opens instead
			if (k->vkCode == VK_ESCAPE && (wp == WM_KEYDOWN || wp == WM_SYSKEYDOWN) && (GetAsyncKeyState(VK_CONTROL) & 0x8000) && !(GetAsyncKeyState(VK_SHIFT) & 0x8000) && !(GetAsyncKeyState(VK_MENU) & 0x8000))
			{
				HWND fg = GetForegroundWindow();
				DWORD pid = 0;
				if (fg) GetWindowThreadProcessId(fg, &pid);
				HWND d = FindWindowW(L"DomainDockMain", nullptr);
				if (pid && PidElevated(pid) && DockWantsKey(d)) { PostMessageW(d, g_relayMsg, 0, 0); return 1; }
			}
			bool keyDown = wp == WM_KEYDOWN || wp == WM_SYSKEYDOWN;
			// 2.1.0-test44, "Windows' Start off" (winkey_remap.cpp): the Windows keys arrive as F24. Toolbox turns F24
			// back into the Windows key where the dock cannot: over an elevated window (the dock opens its Start via the
			// relay message) and when the dock is off or does not have the key (then Windows gets its own Windows key, so
			// its Start opens as usual). With another key Windows gets "Win + that key"; Win+L locks.
			if (k->vkCode == VK_F24)
			{
				if (keyDown)
				{
					if (!g_fDown)
					{
						g_fDown = true; g_fCombo = false; g_fInj = false;
						HWND d = FindWindowW(L"DomainDockMain", nullptr);
						// audit 2: a hung dock counts as absent (Windows gets its own Windows key)
						bool wants = DockWantsKey(d) && !IsHungAppWindow(d);
						HWND fg = GetForegroundWindow();
						DWORD pid = 0;
						if (fg) GetWindowThreadProcessId(fg, &pid);
						g_fMode = !wants ? 2 : (pid && PidElevated(pid)) ? 1 : 0;   // 0 the dock does it, 1 relay to the dock, 2 Windows' own key
						if (g_fMode && pid && RemoteProcess(pid)) g_fMode = 3;   // 3: a remote / VM client in front: the real key, down and up as pressed
					}
					if (g_fMode == 3) { SendWin(true); return 1; }
					return g_fMode ? 1 : CallNextHookEx(nullptr, code, wp, lp);
				}
				bool lone = g_fDown && !g_fCombo, inj = g_fInj;
				int mode = g_fMode;
				g_fDown = false; g_fInj = false;
				if (!mode) return CallNextHookEx(nullptr, code, wp, lp);
				if (mode == 3) { SendWin(false); return 1; }
				if (inj) SendWin(false);
				if (lone)
				{
					if (mode == 1) { if (HWND d = FindWindowW(L"DomainDockMain", nullptr)) PostMessageW(d, g_relayMsg, 0, 0); }
					else { SendWin(true); SendWin(false); }
				}
				return 1;
			}
			if (g_fDown && g_fMode && g_fMode != 3 && keyDown)
			{
				g_fCombo = true;
				bool mods = (GetAsyncKeyState(VK_CONTROL) & 0x8000) || (GetAsyncKeyState(VK_SHIFT) & 0x8000) || (GetAsyncKeyState(VK_MENU) & 0x8000);
				if (!g_fInj && !mods && k->vkCode == 'L') { LockWorkStation(); return 1; }
				if (!g_fInj)
				{
					INPUT in[2]{};
					in[0].type = in[1].type = INPUT_KEYBOARD;
					in[0].ki.wVk = VK_LWIN; in[0].ki.dwFlags = KEYEVENTF_EXTENDEDKEY; in[0].ki.dwExtraInfo = kMark;
					in[1].ki.wVk = (WORD)k->vkCode; in[1].ki.wScan = (WORD)k->scanCode; in[1].ki.dwFlags = (k->flags & LLKHF_EXTENDED) ? KEYEVENTF_EXTENDEDKEY : 0; in[1].ki.dwExtraInfo = kMark;
					SendInput(2, in, sizeof(INPUT));
					g_fInj = true;
					return 1;
				}
			}
			bool win = k->vkCode == VK_LWIN || k->vkCode == VK_RWIN;
			if (win && keyDown && !g_down)
			{
				g_down = true;
				g_combo = false;
				g_active = false;
				HWND fg = GetForegroundWindow();
				DWORD pid = 0;
				if (fg) GetWindowThreadProcessId(fg, &pid);
				if (pid && PidElevated(pid) && !RemoteProcess(pid)) g_active = DockWantsKey(FindWindowW(L"DomainDockMain", nullptr));
			}
			else if (win && !keyDown)
			{
				bool lone = g_down && !g_combo && g_active;
				g_down = false;
				if (lone)
				{
					INPUT in[3]{};
					for (auto& i : in) { i.type = INPUT_KEYBOARD; i.ki.dwExtraInfo = kMark; }
					in[0].ki.wVk = 0xE8;
					in[1].ki.wVk = 0xE8;
					in[1].ki.dwFlags = KEYEVENTF_KEYUP;
					in[2].ki.wVk = (WORD)k->vkCode;
					in[2].ki.dwFlags = KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY;
					SendInput(3, in, sizeof(INPUT));
					if (HWND d = FindWindowW(L"DomainDockMain", nullptr)) PostMessageW(d, g_relayMsg, 0, 0);
					return 1;
				}
			}
			else if (g_down && keyDown) g_combo = true;
		}
	}
	return CallNextHookEx(nullptr, code, wp, lp);
}

DWORD WINAPI Thread(void*)
{
	g_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Proc, GetModuleHandleW(nullptr), 0);
	// Windows silently drops a low-level hook that once took too long: put in again every 15 s (new first, then old out)
	SetTimer(nullptr, 0, 15000, nullptr);
	MSG m;
	while (GetMessageW(&m, nullptr, 0, 0) > 0)
		if (m.message == WM_TIMER && !g_down && !g_fDown)
			if (HHOOK h = SetWindowsHookExW(WH_KEYBOARD_LL, Proc, GetModuleHandleW(nullptr), 0)) { if (g_hook) UnhookWindowsHookEx(g_hook); g_hook = h; }
	if (g_hook) UnhookWindowsHookEx(g_hook);
	return 0;
}
} // namespace

void StartWinKeyRelay()
{
	g_relayMsg = RegisterWindowMessageW(L"DomainDock.WinKeyRelay");
	if (HANDLE h = CreateThread(nullptr, 0, Thread, nullptr, 0, nullptr))
	{
		SetThreadPriority(h, THREAD_PRIORITY_TIME_CRITICAL);   // it runs only for a key event
		CloseHandle(h);
	}
}
