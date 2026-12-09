// Toolbox: the "Domain Dock" tool (2.1.0 Test 9). Settings of the dock-style taskbar that ships with Domain OS
// (C:\Program Files\Domain OS\DomainDock.exe, its own program). The dock runs as the signed-in user, never elevated:
// Toolbox (elevated) starts it through Explorer and talks to it only through its command line (--reload, --restore)
// and its settings file %APPDATA%\Domain OS\Dock\settings.ini. "Bring back the Windows taskbar" always works, even
// when the dock is not running.
#include <windows.h>
#include <tlhelp32.h>
#define SECURITY_WIN32
#include <security.h>
#include <shlobj.h>
#include <memory>
#include <string>
#include "app.h"
#include "core.h"
#include "dos_core.h"
#include "shell.h"
#include "ui.h"
#include "widgets.h"

namespace {
struct DockSet {
	double icon = 56, magnify = 108, opacity = 78, menuSize = 100;
	bool dots = true, anim = true, topbar = true, hideTaskbar = true, winKey = true, fullscreen = true, freeBottom = true;
	int corners = 2, accent = 0;
};
DockSet g_ds;
bool g_dsLoaded = false;
std::string g_dsNote;
ULONGLONG g_dsLastPoll = 0;
bool g_running = false, g_autostart = false;

std::wstring SettingsFile()
{
	wchar_t* p = nullptr;
	std::wstring d;
	if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_RoamingAppData, 0, nullptr, &p))) { d = p; CoTaskMemFree(p); }
	d += L"\\Domain OS\\Dock";
	SHCreateDirectoryExW(nullptr, d.c_str(), nullptr);
	return d + L"\\settings.ini";
}
std::wstring DockExe()
{
	wchar_t p[MAX_PATH];
	ExpandEnvironmentStringsW(L"%ProgramFiles%\\Domain OS\\DomainDock.exe", p, MAX_PATH);
	return p;
}
bool Installed() { return GetFileAttributesW(DockExe().c_str()) != INVALID_FILE_ATTRIBUTES; }
const wchar_t* kRun = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";

void Load()
{
	std::wstring f = SettingsFile();
	auto I = [&](const wchar_t* k, int d) { return (int)GetPrivateProfileIntW(L"dock", k, d, f.c_str()); };
	g_ds.icon = I(L"IconSize", 56); g_ds.menuSize = I(L"MenuSize", 100); g_ds.magnify = I(L"Magnify", 108); g_ds.opacity = I(L"Opacity", 78);
	g_ds.corners = I(L"Corners", 2); g_ds.accent = I(L"Accent", 0);
	g_ds.dots = I(L"RunningDots", 1) != 0; g_ds.anim = I(L"Animations", 1) != 0; g_ds.topbar = I(L"TopBar", 1) != 0;
	g_ds.hideTaskbar = I(L"HideWindowsTaskbar", 1) != 0; g_ds.winKey = I(L"WindowsKeyOpensMenu", 1) != 0; g_ds.fullscreen = I(L"HideInFullScreen", 1) != 0; g_ds.freeBottom = I(L"ReserveSpace", 0) == 0;
	g_dsLoaded = true;
}
void Run(const wchar_t* args)
{
	std::wstring cmd = L"\"" + DockExe() + L"\" " + args;
	STARTUPINFOW si{sizeof(si)};
	PROCESS_INFORMATION pi{};
	if (CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi))
	{
		WaitForSingleObject(pi.hProcess, 6000);
		CloseHandle(pi.hThread);
		CloseHandle(pi.hProcess);
	}
}
void Save()
{
	std::wstring f = SettingsFile();
	auto W = [&](const wchar_t* k, int v) { wchar_t b[16]; swprintf_s(b, L"%d", v); WritePrivateProfileStringW(L"dock", k, b, f.c_str()); };
	W(L"IconSize", (int)g_ds.icon); W(L"MenuSize", (int)g_ds.menuSize); W(L"Magnify", (int)g_ds.magnify); W(L"Opacity", (int)g_ds.opacity); W(L"Corners", g_ds.corners); W(L"Accent", g_ds.accent);
	W(L"RunningDots", g_ds.dots); W(L"Animations", g_ds.anim); W(L"TopBar", g_ds.topbar); W(L"HideWindowsTaskbar", g_ds.hideTaskbar);
	W(L"WindowsKeyOpensMenu", g_ds.winKey); W(L"HideInFullScreen", g_ds.fullscreen); W(L"ReserveSpace", !g_ds.freeBottom);
	if (g_running) Run(L"--reload");
}
void Poll()
{
	ULONGLONG now = GetTickCount64();
	if (now - g_dsLastPoll < 700) return;
	g_dsLastPoll = now;
	g_running = FindWindowW(L"DomainDockMain", nullptr) != nullptr;
	HKEY k;
	g_autostart = false;
	if (RegOpenKeyExW(HKEY_CURRENT_USER, kRun, 0, KEY_QUERY_VALUE, &k) == ERROR_SUCCESS)
	{
		g_autostart = RegQueryValueExW(k, L"Domain Dock", nullptr, nullptr, nullptr, nullptr) == ERROR_SUCCESS;
		RegCloseKey(k);
	}
}
// The logon task "\\Domain OS\\Domain Dock" (owner 2026-12-05: the dock must start fast after a restart): starts the dock
// right at sign-in, as the user and not elevated, normal priority, no time limit. The dock only runs from it while the
// autostart value exists (the switch), so Undo, which removes that value, also stops the task from doing anything.
const wchar_t* kDockTask = L"\\Domain OS\\Domain Dock";
bool RunHidden(const std::wstring& args)
{
	std::wstring cmd = L"schtasks.exe " + args;
	STARTUPINFOW si{sizeof(si)};
	PROCESS_INFORMATION pi{};
	if (!CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) return false;
	WaitForSingleObject(pi.hProcess, 15000);
	DWORD code = 1;
	GetExitCodeProcess(pi.hProcess, &code);
	CloseHandle(pi.hThread);
	CloseHandle(pi.hProcess);
	return code == 0;
}
bool DockTaskCreate()
{
	wchar_t user[256];
	DWORD n = 256;
	if (!GetUserNameExW(NameSamCompatible, user, &n)) return false;
	std::wstring xml = L"<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n"
		L"<Task version=\"1.4\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">"
		L"<RegistrationInfo><Author>Domain OS</Author><Description>Starts Domain Dock at sign-in (only while it is turned on).</Description></RegistrationInfo>"
		L"<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>" + std::wstring(user) + L"</UserId></LogonTrigger></Triggers>"
		L"<Principals><Principal id=\"Author\"><UserId>" + std::wstring(user) + L"</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>"
		L"<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"
		L"<AllowHardTerminate>true</AllowHardTerminate><StartWhenAvailable>false</StartWhenAvailable><RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>"
		L"<IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings><AllowStartOnDemand>true</AllowStartOnDemand><Enabled>true</Enabled><Hidden>false</Hidden>"
		L"<RunOnlyIfIdle>false</RunOnlyIfIdle><WakeToRun>false</WakeToRun><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority></Settings>"
		L"<Actions Context=\"Author\"><Exec><Command>\"" + DockExe() + L"\"</Command><Arguments>--logon</Arguments></Exec></Actions></Task>";
	wchar_t tmp[MAX_PATH];
	GetTempPathW(MAX_PATH, tmp);
	std::wstring file = std::wstring(tmp) + L"DomainDock-task.xml";
	HANDLE f = CreateFileW(file.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, 0, nullptr);
	if (f == INVALID_HANDLE_VALUE) return false;
	DWORD w = 0;
	const wchar_t bom = 0xFEFF;
	WriteFile(f, &bom, 2, &w, nullptr);
	WriteFile(f, xml.c_str(), (DWORD)(xml.size() * sizeof(wchar_t)), &w, nullptr);
	CloseHandle(f);
	bool ok = RunHidden(L"/Create /TN \"" + std::wstring(kDockTask) + L"\" /XML \"" + file + L"\" /F");
	DeleteFileW(file.c_str());
	core::Log(ok ? "Domain Dock: logon task created (starts without the Windows start-up delay)" : "Domain Dock: logon task not created, the autostart value starts the dock", ok ? core::Sev::Info : core::Sev::Warn);
	return ok;
}
void DockTaskDelete() { RunHidden(L"/Delete /TN \"" + std::wstring(kDockTask) + L"\" /F"); }
bool DockTaskExists() { return RunHidden(L"/Query /TN \"" + std::wstring(kDockTask) + L"\""); }

} // namespace
bool WinRemapOn();   // winkey_remap.cpp
std::wstring WinRemapSet(bool on);
void WinRemapMarkRemovedThisBoot();
namespace {
// "Windows Start menu off completely": the state Windows applied at start-up (boot) and the one written now; they differ
// until the next restart. 2.1.0-test45 (owner): ON by default with the dock, OFF by itself with "Bring back the
// Windows taskbar".
int g_remapBoot = -1, g_remapNow = -1;
void RemapRead() { if (g_remapBoot < 0) g_remapBoot = g_remapNow = WinRemapOn() ? 1 : 0; }
bool RemapTo(bool on)
{
	RemapRead();
	if ((g_remapNow == 1) == on) return false;
	std::wstring err = WinRemapSet(on);
	if (err.empty()) g_remapNow = on ? 1 : 0;
	core::Log(err.empty() ? (on ? "Windows Start menu off completely: on (applies after a restart)" : "Windows Start menu off completely: off, the Windows keys come back after a restart")
	                      : "Windows Start menu off completely: the key remapping could not be changed", err.empty() ? core::Sev::Info : core::Sev::Warn);
	return err.empty();
}
// The key remapping applies only at start-up: Windows restarts in 60 s after a warning (shutdown.exe shows its own
// notice too); "Cancel" stops it (shutdown /a) and the change waits for the next restart. Off the UI thread.
void RestartWithWarning(bool on)
{
	struct A { std::wstring text, title; };
	auto* a = new A{ ui::Wide(on ? L::T("The Domain OS menu replaces the Windows Start menu completely. The PC restarts in 60 seconds to apply it: save your work. OK restarts now, Cancel restarts later by yourself.")
	                             : L::T("The Windows Start menu comes back. The PC restarts in 60 seconds to apply it: save your work. OK restarts now, Cancel restarts later by yourself.")),
	                 ui::Wide(L::T("Restart to apply")) };
	if (HANDLE t = CreateThread(nullptr, 0, [](void* p) -> DWORD {
		std::unique_ptr<A> a((A*)p);
		wchar_t cmd[] = L"shutdown.exe /r /t 60 /d p:4:1 /c \"Domain OS: restart to apply the Start menu change\"";
		STARTUPINFOW si{ sizeof si }; si.dwFlags = STARTF_USESHOWWINDOW; si.wShowWindow = SW_HIDE; PROCESS_INFORMATION pi{};
		if (CreateProcessW(nullptr, cmd, nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) { WaitForSingleObject(pi.hProcess, 5000); CloseHandle(pi.hThread); CloseHandle(pi.hProcess); }
		int r = MessageBoxW(nullptr, a->text.c_str(), a->title.c_str(), MB_OKCANCEL | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND);
		wchar_t now[] = L"shutdown.exe /r /t 0 /d p:4:1", abort_[] = L"shutdown.exe /a";
		if (CreateProcessW(nullptr, r == IDOK ? now : abort_, nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) { CloseHandle(pi.hThread); CloseHandle(pi.hProcess); }
		core::Log(r == IDOK ? "Restart now (Start menu change)" : "Restart cancelled: the Start menu change applies at the next restart");
		return 0;
	}, a, 0, nullptr)) CloseHandle(t);
	else delete a;
}
void Enable()
{
	bool restart = RemapTo(true);   // on by default with the dock
	{ HKEY k; if (RegCreateKeyExW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Domain OS\\Toolbox", 0, nullptr, 0, KEY_WRITE | KEY_WOW64_64KEY, nullptr, &k, nullptr) == ERROR_SUCCESS) { DWORD v = 1; RegSetValueExW(k, L"WinRemapDefaultDone", 0, REG_DWORD, (const BYTE*)&v, sizeof v); RegCloseKey(k); } }
	std::wstring v = L"\"" + DockExe() + L"\"";
	HKEY k;
	if (RegCreateKeyExW(HKEY_CURRENT_USER, kRun, 0, nullptr, 0, KEY_SET_VALUE, nullptr, &k, nullptr) == ERROR_SUCCESS)
	{
		RegSetValueExW(k, L"Domain Dock", 0, REG_SZ, (const BYTE*)v.c_str(), (DWORD)((v.size() + 1) * sizeof(wchar_t)));
		RegCloseKey(k);
	}
	DockTaskCreate();
	// started through Explorer so it runs as the signed-in user, not elevated like Toolbox
	ShellExecuteW(nullptr, L"open", L"explorer.exe", v.c_str(), nullptr, SW_SHOWNORMAL);
	g_dsLastPoll = 0;
	if (restart) RestartWithWarning(true);
}
void Disable()
{
	HKEY k;
	if (RegOpenKeyExW(HKEY_CURRENT_USER, kRun, 0, KEY_SET_VALUE, &k) == ERROR_SUCCESS)
	{
		RegDeleteValueW(k, L"Domain Dock");
		RegCloseKey(k);
	}
	DockTaskDelete();
	Run(L"--restore");   // closes the dock and puts the Windows taskbar back exactly as it was
	if (RemapTo(false)) RestartWithWarning(false);   // the Windows keys back too: with the Windows taskbar comes the Windows Start
	g_dsLastPoll = 0;
}
} // namespace

// 2.1.0-test70 (owner 2026-12-09: "the dock goes into the black box until better times: cut it out of Toolbox and
// wherever possible, keep the sources"): Toolbox no longer carries, updates or offers Domain Dock. Where a dock is still
// set up from an earlier version, it is taken off once, outside a game: closed with its own --restore (the Windows
// taskbar and Start come back exactly as they were), its autostart value and logon task removed, the Windows-key
// remapping ("Windows Start menu off completely") put back to the value the PC had (the keys return after the next
// restart; until then Toolbox's relay keeps turning F24 into the Windows key), and DomainDock.exe deleted. The dock's
// own settings in %APPDATA%\Domain OS\Dock stay. The sources stay in dock/.
static void KillDocks()
{
	HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
	if (snap == INVALID_HANDLE_VALUE) return;
	PROCESSENTRY32W e{sizeof e};
	for (BOOL ok = Process32FirstW(snap, &e); ok; ok = Process32NextW(snap, &e))
		if (!_wcsicmp(e.szExeFile, L"DomainDock.exe"))
			if (HANDLE h = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, FALSE, e.th32ProcessID)) { TerminateProcess(h, 0); WaitForSingleObject(h, 3000); CloseHandle(h); }
	CloseHandle(snap);
}
static DWORD WINAPI DockRetireThread(void*)
{
	HKEY k;
	bool runVal = false;
	if (RegOpenKeyExW(HKEY_CURRENT_USER, kRun, 0, KEY_QUERY_VALUE, &k) == ERROR_SUCCESS) { runVal = RegQueryValueExW(k, L"Domain Dock", nullptr, nullptr, nullptr, nullptr) == ERROR_SUCCESS; RegCloseKey(k); }
	bool running = FindWindowW(L"DomainDockMain", nullptr) != nullptr, task = DockTaskExists(), installed = Installed(), remap = WinRemapOn();
	if (!runVal && !running && !task && !installed && !remap) return 0;   // nothing of the dock on this PC
	for (int i = 0; i < 120 && core::TakeJson(dos_shell_state())["game_running"].Bool(); ++i) Sleep(30000);   // never during a game
	if (core::TakeJson(dos_shell_state())["game_running"].Bool()) { core::Log("Domain Dock: removal postponed, a game is running"); return 0; }
	if (installed && (running || FindWindowW(L"DomainDockMain", nullptr)))
	{
		Run(L"--restore");   // the dock ends itself and puts the Windows taskbar back
		for (int i = 0; i < 50 && FindWindowW(L"DomainDockMain", nullptr); ++i) Sleep(100);
	}
	KillDocks();   // its guard (or a dock that did not answer): the guard puts the taskbar back as it ends
	if (runVal && RegOpenKeyExW(HKEY_CURRENT_USER, kRun, 0, KEY_SET_VALUE, &k) == ERROR_SUCCESS) { RegDeleteValueW(k, L"Domain Dock"); RegCloseKey(k); }
	if (task) DockTaskDelete();
	std::string keys;
	if (remap)
	{
		std::wstring err = WinRemapSet(false);
		keys = err.empty() ? " The Windows keys come back after the next restart." : " The Windows-key remapping could not be put back.";
		if (err.empty()) { WinRemapMarkRemovedThisBoot(); app::TrayInfo(L::T("Domain Dock is removed. The Windows keys come back after the next restart.")); }
	}
	std::wstring exe = DockExe();
	if (installed && !DeleteFileW(exe.c_str()) && GetFileAttributesW(exe.c_str()) != INVALID_FILE_ATTRIBUTES) MoveFileExW(exe.c_str(), nullptr, MOVEFILE_DELAY_UNTIL_REBOOT);
	DeleteFileW((exe + L".old").c_str());
	DeleteFileW((exe + L".new").c_str());
	core::Log("Domain Dock removed: the Windows taskbar and Start are back, its autostart and logon task are gone." + keys, core::Sev::Info);
	return 0;
}
void DockRetire()
{
	if (HANDLE t = CreateThread(nullptr, 0, DockRetireThread, nullptr, 0, nullptr)) CloseHandle(t);
}

void Shell::DrawDockWindow(ImRect r)
{
	if (!g_dsLoaded) Load();
	Poll();
	float pad = ui::S(24);
	ImGui::SetCursorScreenPos(ImVec2(r.Min.x + pad, r.Min.y + ui::S(16)));
	ui::BeginScroll("##dockscroll", ImVec2(r.GetWidth() - pad * 2, r.GetHeight() - ui::S(24)));
	// the Box (an ImGui group) must end before EndScroll: it lives in this inner block
	DrawDockBody(std::min(r.GetWidth() - pad * 2, ui::S(760)));
	ui::EndScroll();
}

void Shell::DrawDockBody(float width)
{
	ui::Box box(ImGui::GetCursorScreenPos().x, ImGui::GetCursorScreenPos().x + width);
	if (!Installed())
	{
		ui::Note(L::T("Domain Dock is not installed. It comes with the Domain OS playbook (2.4.9 test and newer)."));
		return;
	}
	ui::Pill(g_running ? L::T("Running") : L::T("Off"), g_running, ui::Thick(0, 0, 0, 6));
	ui::Note(g_running ? (g_ds.hideTaskbar ? L::T("The Windows taskbar is hidden while the dock runs.") : L::T("The Windows taskbar stays visible.")) : L::T("The Windows taskbar is in use."), ui::Thick(0, 0, 0, 12));
	{
		ui::ButtonStyle b = ui::BtnStyle(220);
		if (!g_running || !g_autostart)
		{
			ui::Primary(b);
			if (ui::Button(L::T("Turn on Domain Dock") + "##dockon", b)) { Enable(); g_dsNote = L::T("Domain Dock starts now and at every sign-in."); }
		}
		else if (ui::Button(L::T("Bring back the Windows taskbar") + "##dockoff", b)) { Disable(); g_dsNote = L::T("The Windows taskbar is back; Domain Dock no longer starts at sign-in."); }
	}
	if (!g_dsNote.empty()) ui::Note(g_dsNote, ui::Thick(0, 6, 0, 0));
	ui::Separator(ui::Thick(0, 16, 0, 12));

	bool changed = false;
	ui::Head(L::T("Dock"));
	ui::Text(L::T("Icon size") + ": " + std::to_string((int)g_ds.icon) + " px");
	if (ui::Slider("##dicon", g_ds.icon, 28, 84, 360, 1)) changed = true;
	ui::Text(L::T("Growth under the mouse") + ": " + std::to_string((int)g_ds.magnify) + " %", 0, "Text", false, false, ui::Thick(0, 10, 0, 0));
	if (ui::Slider("##dmag", g_ds.magnify, 100, 115, 360, 1)) changed = true;
	ui::Text(L::T("Panel opacity") + ": " + std::to_string((int)g_ds.opacity) + " %", 0, "Text", false, false, ui::Thick(0, 10, 0, 0));
	if (ui::Slider("##dop", g_ds.opacity, 30, 100, 360, 1)) changed = true;
	ui::Space(10);
	if (ui::CheckRow("##ddots", L::T("Dots under running programs"), "", g_ds.dots)) changed = true;
	ui::Space(6);
	if (ui::CheckRow("##danim", L::T("Animations"), L::T("Growth under the mouse, opening and closing of the menu."), g_ds.anim)) changed = true;
	ui::Space(6);
	bool rose = g_ds.accent == 0;
	if (ui::CheckRow("##dfree", L::T("Windows use the whole screen height"), L::T("The dock slides down when a window reaches it and comes back when the mouse touches the bottom edge. Off: the dock keeps its strip free of windows."), g_ds.freeBottom)) changed = true;
	ui::Space(6);
	if (ui::CheckRow("##dacc", L::T("Domain OS pink outline and dots"), L::T("Off: neutral grey."), rose)) { g_ds.accent = rose ? 0 : 1; changed = true; }
	ui::Separator(ui::Thick(0, 16, 0, 12));
	ui::Head(L::T("Menu and top bar"));
	ui::Text(L::T("Menu size") + ": " + std::to_string((int)g_ds.menuSize) + " %");
	if (ui::Slider("##dmenu", g_ds.menuSize, 60, 100, 360, 1)) changed = true;
	ui::Space(10);
	if (ui::CheckRow("##dwin", L::T("The Windows key opens the Domain OS menu"), L::T("In games too. Win+<key> shortcuts keep working. Off: the Windows key opens the Windows Start menu."), g_ds.winKey)) changed = true;
	// 2.1.0-test46 (owner): no separate switch for "Windows Start menu off completely": it follows the main button (on
	// with the dock, off with "Bring back the Windows taskbar"), and the PC restarts after a warning to apply it.
	ui::Space(6);
	if (ui::CheckRow("##dbar", L::T("Top bar"), L::T("Clock, sound, network, language and the tray button."), g_ds.topbar)) changed = true;
	ui::Space(6);
	if (ui::CheckRow("##dfull", L::T("Hide in full-screen games"), L::T("The dock and the top bar disappear while a full-screen app is in front and draw nothing."), g_ds.fullscreen)) changed = true;
	ui::Space(6);
	if (ui::CheckRow("##dtask", L::T("Hide the Windows taskbar while the dock runs"), L::T("Off: both are visible."), g_ds.hideTaskbar)) changed = true;
	if (changed) Save();
	ui::Separator(ui::Thick(0, 16, 0, 12));
	ui::Note(L::T("If anything goes wrong: Bring back the Windows taskbar above, Undo Domain OS, or simply restart: the dock never stays in the way, a guard process puts the taskbar back if the dock ends."));
	ui::Note(L::T("Domain Dock is updated together with Toolbox: a new Toolbox brings the new dock and replaces it by itself."), ui::Thick(0, 8, 0, 0));
}
