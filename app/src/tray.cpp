#include "tray.h"
#include "tray_panel.h"
#include "core.h"
#include "core_bridge.h"
#include "dos_core.h"
#include "json.h"

#include <shellapi.h>

#include <cwchar>

#include "core.h"
#include "ui.h"

namespace {
constexpr UINT kId = 1;
const wchar_t* kText = L"Domain OS Toolbox";

void Copy(wchar_t* dst, size_t cap, const std::wstring& s)
{
	size_t n = s.size() < cap - 1 ? s.size() : cap - 1;
	wmemcpy(dst, s.c_str(), n);
	dst[n] = 0;
}
} // namespace

Tray::Tray(HWND owner, std::function<void()> open, std::function<void()> exit)
	: hwnd_(owner), open_(std::move(open)), exit_(std::move(exit))
{
	// The same icon as the window (app.ico, resource 1), at the tray's own size (SystemInformation.SmallIconSize).
	HINSTANCE inst = GetModuleHandleW(nullptr);
	icon_ = (HICON)LoadImageW(inst, MAKEINTRESOURCEW(1), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR);
	if (icon_ == nullptr) icon_ = LoadIconW(nullptr, IDI_APPLICATION);
	taskbarCreated_ = RegisterWindowMessageW(L"TaskbarCreated");
	// 2.1.0-test49 (autostart check): Toolbox runs elevated and starts at sign-in, often before Explorer's taskbar exists,
	// so the first NIM_ADD can fail. Explorer's "taskbar created" broadcast is the signal to add again, but Windows does
	// not pass it from Explorer to an elevated window unless the window lets it through; and a retry every 2 s (for up to
	// 3 minutes) covers a start before Explorer at all.
	if (taskbarCreated_) ChangeWindowMessageFilterEx(hwnd_, taskbarCreated_, MSGFLT_ALLOW, nullptr);
	Add();
	if (!added_) SetTimer(hwnd_, kRetryTimer, 2000, nullptr);
}

Tray::~Tray()
{
	NOTIFYICONDATAW d{};
	d.cbSize = sizeof d;
	d.hWnd = hwnd_;
	d.uID = kId;
	Shell_NotifyIconW(NIM_DELETE, &d);
	if (icon_ != nullptr) DestroyIcon(icon_);
}

void Tray::Add()
{
	NOTIFYICONDATAW d{};
	d.cbSize = sizeof d;
	d.hWnd = hwnd_;
	d.uID = kId;
	d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
	d.uCallbackMessage = WM_APP_TRAY;
	d.hIcon = icon_;
	Copy(d.szTip, sizeof d.szTip / sizeof d.szTip[0], kText);
	Shell_NotifyIconW(NIM_DELETE, &d);   // an icon still there (a broadcast after a good add) would make NIM_ADD fail
	added_ = Shell_NotifyIconW(NIM_ADD, &d) != FALSE;
}

void Tray::Balloon(const std::string& text, DWORD icon)
{
	NOTIFYICONDATAW d{};
	d.cbSize = sizeof d;
	d.hWnd = hwnd_;
	d.uID = kId;
	d.uFlags = NIF_INFO;
	d.uTimeout = 5000;
	d.dwInfoFlags = icon;
	Copy(d.szInfoTitle, sizeof d.szInfoTitle / sizeof d.szInfoTitle[0], kText);
	Copy(d.szInfo, sizeof d.szInfo / sizeof d.szInfo[0], ui::Wide(text));
	Shell_NotifyIconW(NIM_MODIFY, &d);
}

void Tray::Notice(const std::string& text) { Balloon(text, NIIF_ERROR); }

void Tray::Info(const std::string& text) { Balloon(text, NIIF_INFO); }

void Tray::Menu()
{
	// The panel in the look of the tools view (tray_panel.cpp): the session, both optimizers, Open / Put all back / Exit.
	POINT pt;
	GetCursorPos(&pt);
	traypanel::Show(hwnd_, pt, open_, exit_);
}

bool Tray::Handle(UINT msg, WPARAM wp, LPARAM lp)
{
	if (msg == taskbarCreated_ && taskbarCreated_ != 0)
	{
		Add();   // Explorer restarted: the icon is added again (NotifyIcon does the same)
		if (!added_) SetTimer(hwnd_, kRetryTimer, 2000, nullptr);
		return true;
	}
	if (msg == WM_TIMER && wp == kRetryTimer)
	{
		Add();
		if (added_ || ++retries_ >= 90) { KillTimer(hwnd_, kRetryTimer); retries_ = 0; core::Log(added_ ? "Tray icon added (the taskbar was not ready at start)" : "Tray icon: the taskbar did not answer for 3 minutes", added_ ? core::Sev::Info : core::Sev::Warn); }
		return true;
	}
	if (msg != WM_APP_TRAY) return false;
	switch ((UINT)lp)
	{
	// Windows sends UP, DBLCLK, UP for a double click: the panel of the first UP goes, the second UP opens none.
	case WM_LBUTTONDBLCLK:
		skipUp_ = true;
		traypanel::Hide();
		if (open_) open_();
		break;
	case WM_LBUTTONUP:
		if (skipUp_)
		{
			skipUp_ = false;
			break;
		}
		[[fallthrough]];
	case WM_RBUTTONUP:
		Menu();
		break;
	default:
		break;
	}
	return true;
}
