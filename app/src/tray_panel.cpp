#include "tray_panel.h"

#include <dwmapi.h>
#include <windowsx.h>

#include <algorithm>
#include <cmath>
#include <string>

#include "core.h"
#include "core_bridge.h"
#include "dos_core.h"
#include "json.h"
#include "ui.h"

namespace {

const wchar_t* kClass = L"DosTrayPanel";
// the tokens of the tools view
const COLORREF cBg = RGB(0x08, 0x08, 0x0A), cPanel = RGB(0x10, 0x10, 0x13), cRaise = RGB(0x14, 0x14, 0x17), cLine = RGB(0x1A, 0x1A, 0x1C), cLine2 = RGB(0x28, 0x28, 0x2A);
const COLORREF cT1 = RGB(0xF4, 0xF4, 0xF5), cT2 = RGB(0xA1, 0xA1, 0xAA), cT3 = RGB(0x8B, 0x8B, 0x94), cT4 = RGB(0x52, 0x52, 0x5B), cAcc = RGB(0xF4, 0xB6, 0xCB), cInk = RGB(0x0B, 0x0B, 0x0C), cEdge = RGB(0x3F, 0x3F, 0x46);

struct Panel {
	HWND hwnd = nullptr, owner = nullptr;
	float k = 1;            // DPI scale
	int hover = -1;         // 0 game row, 1 system row, 2 open, 3 put back, 4 exit
	json::Value st, opt;
	std::function<void()> open, exit;
	HFONT fUi = nullptr, fUiB = nullptr, fSmall = nullptr, fMono = nullptr, fMonoS = nullptr;
	RECT hit[5]{};
};
Panel g;
bool g_fonts = false;

int S(float v) { return (int)std::lround(v * g.k); }

void LoadFonts()
{
	if (g_fonts) return;
	g_fonts = true;
	HMODULE m = GetModuleHandleW(nullptr);
	for (const wchar_t* name : {L"GOLOS_REGULAR", L"GOLOS_MEDIUM", L"MONO_REGULAR", L"MONO_MEDIUM"})
	{
		HRSRC r = FindResourceW(m, name, MAKEINTRESOURCEW(10));
		HGLOBAL gl = r ? LoadResource(m, r) : nullptr;
		DWORD n = 0;
		if (gl) AddFontMemResourceEx(LockResource(gl), SizeofResource(m, r), nullptr, &n);
	}
}

HFONT Font(const wchar_t* face, float px, int weight)
{
	return CreateFontW(-S(px), 0, 0, 0, weight, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, face);
}

void MakeFonts()
{
	for (HFONT* f : {&g.fUi, &g.fUiB, &g.fSmall, &g.fMono, &g.fMonoS})
		if (*f) DeleteObject(*f);
	g.fUi = Font(L"Golos Text", 13, FW_MEDIUM);
	g.fUiB = Font(L"Golos Text", 13, FW_MEDIUM);
	g.fSmall = Font(L"Golos Text", 11.5f, FW_NORMAL);
	g.fMono = Font(L"JetBrains Mono", 10, FW_MEDIUM);
	g.fMonoS = Font(L"JetBrains Mono", 10, FW_NORMAL);
}

std::wstring Upper(std::wstring s)
{
	if (!s.empty()) CharUpperBuffW(s.data(), (DWORD)s.size());
	return s;
}

void Fill(HDC dc, RECT r, COLORREF c)
{
	SetDCBrushColor(dc, c);
	FillRect(dc, &r, (HBRUSH)GetStockObject(DC_BRUSH));
}

void Text(HDC dc, HFONT f, COLORREF c, int x, int y, const std::wstring& s, int spacing = 0, bool right = false, int maxW = 0)
{
	SelectObject(dc, f);
	SetTextColor(dc, c);
	SetTextCharacterExtra(dc, spacing);
	SIZE sz{};
	GetTextExtentPoint32W(dc, s.c_str(), (int)s.size(), &sz);
	RECT r{right ? x - sz.cx : x, y, right ? x : (maxW > 0 ? x + maxW : x + sz.cx + 2), y + sz.cy + 2};
	DrawTextW(dc, s.c_str(), (int)s.size(), &r, DT_SINGLELINE | DT_NOPREFIX | (maxW > 0 ? DT_END_ELLIPSIS : DT_NOCLIP));
	SetTextCharacterExtra(dc, 0);
}

/// Caps label in the mono face, letter-spaced, like the labels of the tools view.
void Lbl(HDC dc, COLORREF c, int x, int y, const std::string& s, bool right = false, bool medium = true)
{
	Text(dc, medium ? g.fMono : g.fMonoS, c, x, y, Upper(ui::Wide(s)), S(1.4f), right);
}

void Switch(HDC dc, int x, int y, bool on)
{
	RECT r{x, y, x + S(30), y + S(16)};
	Fill(dc, r, on ? cAcc : cEdge);
	RECT in{r.left + 1, r.top + 1, r.right - 1, r.bottom - 1};
	Fill(dc, in, on ? cInk : cRaise);
	RECT knob{on ? r.right - S(14) : r.left + S(3), r.top + S(3), on ? r.right - S(3) : r.left + S(14), r.bottom - S(3)};
	Fill(dc, knob, on ? cAcc : cT4);
}

void Mark(HDC dc, int cx, int cy)
{
	// four small squares on their corner, one filled: the project mark
	int q = S(3.2f), d = S(4.6f);
	POINT c[4] = {{cx, cy - d}, {cx + d, cy}, {cx, cy + d}, {cx - d, cy}};
	for (int i = 0; i < 4; i++)
	{
		POINT p[4] = {{c[i].x, c[i].y - q}, {c[i].x + q, c[i].y}, {c[i].x, c[i].y + q}, {c[i].x - q, c[i].y}};
		SetDCPenColor(dc, cT1);
		SetDCBrushColor(dc, i == 0 ? cT1 : cPanel);
		SelectObject(dc, GetStockObject(DC_PEN));
		SelectObject(dc, GetStockObject(DC_BRUSH));
		Polygon(dc, p, 4);
	}
}

std::string Elapsed(double s)
{
	if (s < 0) return "\xE2\x80\x94";
	int t = (int)s;
	char b[32];
	if (t >= 3600) snprintf(b, sizeof b, "%d:%02d:%02d", t / 3600, t / 60 % 60, t % 60);
	else snprintf(b, sizeof b, "%02d:%02d", t / 60, t % 60);
	return b;
}

const int kW = 320;
int Height() { return S(52 + 84 + 34 + 52 * 1 + 40 + 30); }   // one optimizer row: System threads removed (owner 2026-12-09)

void Paint(HDC dc, RECT rc)
{
	Fill(dc, rc, cPanel);
	SetBkMode(dc, TRANSPARENT);
	int W = rc.right, pad = S(14), y = 0;
	bool gameOn = g.st["on"].Bool(), sysOn = g.st["sys_on"].Bool();
	int state = g.st["state"].Int();
	bool working = state == 2;
	auto hline = [&](int yy) { Fill(dc, RECT{0, yy, W, yy + 1}, cLine); };
	// ---- header
	Mark(dc, pad + S(8), S(26));
	Text(dc, g.fUiB, cT1, pad + S(26), S(17), L"Toolbox");
	SIZE ts{};
	SelectObject(dc, g.fUiB);
	GetTextExtentPoint32W(dc, L"Toolbox", 7, &ts);
	Text(dc, g.fMonoS, cT4, pad + S(26) + ts.cx + S(10), S(20), ui::Wide(g.st["version"].Str()), S(1));
	std::string tag = working ? L::T("Working") : (gameOn || sysOn) ? L::T("Waiting") : L::T("Off");
	{
		SelectObject(dc, g.fMono);
		std::wstring wt = Upper(ui::Wide(tag));
		SetTextCharacterExtra(dc, S(1.4f));
		SIZE sz{};
		GetTextExtentPoint32W(dc, wt.c_str(), (int)wt.size(), &sz);
		SetTextCharacterExtra(dc, 0);
		Lbl(dc, working ? cT1 : cT3, W - pad, S(20), tag, true);
		Fill(dc, RECT{W - pad - sz.cx - S(11), S(23), W - pad - sz.cx - S(6), S(28)}, working ? cAcc : cT4);
	}
	y = S(52);
	hline(y);
	// ---- facts
	std::string game = g.st["game_exe"].Str();
	const std::pair<std::string, std::string> facts[3] = {
		{L::T("Game"), game.empty() ? L::T("not running") : game},
		{L::T("Running"), working ? Elapsed(g.st["applied_age_s"].Num(-1)) : std::string("\xE2\x80\x94")},
		{L::T("Threads"), std::to_string(working ? g.st["threads"].Int() : 0)}};
	for (int i = 0; i < 3; i++)
	{
		int yy = y + S(15) + i * S(21);
		Lbl(dc, cT3, pad, yy, facts[i].first, false, false);
		Lbl(dc, cT1, W - pad, yy, facts[i].second, true);
	}
	y += S(84);
	hline(y);
	Lbl(dc, cT3, pad, y + S(12), "01 \xE2\x80\x94 " + L::T("Optimizers"), false, false);
	y += S(34);
	// ---- the two optimizers
	const json::Value& sys = g.opt["sys"];
	struct Row {
		std::string name, sub;
		bool on;
	} rows[2] = {
		{L::T("Game threads"), working && gameOn ? L::F("{0}: {1} threads", {game, std::to_string(g.st["threads"].Int())}) : L::T("Thread priorities by the game's profile"), gameOn},
		{L::T("System threads"), L::F("{0} programs, {1} rules", {std::to_string(sys["programs"].Int()), std::to_string(sys["rules"].Int())}), sysOn}};
	for (int i = 0; i < 1; i++)   // only Game threads: System threads (lowering background) removed by the owner 2026-12-09
	{
		RECT r{0, y, W, y + S(52)};
		g.hit[i] = r;
		hline(y);
		if (g.hover == i) Fill(dc, RECT{0, y + 1, W, r.bottom}, cRaise);
		if (rows[i].on) Fill(dc, RECT{0, y + 1, S(2), r.bottom}, cAcc);
		Text(dc, g.fMonoS, cT4, pad, y + S(20), i == 0 ? L"01" : L"02");
		Text(dc, g.fUi, cT1, pad + S(32), y + S(9), ui::Wide(rows[i].name));
		Text(dc, g.fSmall, cT3, pad + S(32), y + S(28), ui::Wide(rows[i].sub), 0, false, W - pad * 2 - S(32) - S(40));
		Switch(dc, W - pad - S(30), y + S(18), rows[i].on);
		y += S(52);
	}
	hline(y);
	// ---- the three buttons
	const std::string btn[3] = {L::T("Open"), L::T("Put all back"), L::T("Exit")};
	int bw = W / 3;
	for (int i = 0; i < 3; i++)
	{
		RECT r{bw * i, y + 1, i == 2 ? W : bw * (i + 1), y + S(40)};
		g.hit[2 + i] = r;
		if (g.hover == 2 + i) Fill(dc, r, cRaise);
		if (i) Fill(dc, RECT{r.left, r.top, r.left + 1, r.bottom}, cLine);
		SelectObject(dc, g.fMono);
		std::wstring wt = Upper(ui::Wide(btn[i]));
		SetTextCharacterExtra(dc, S(1.4f));
		SIZE sz{};
		GetTextExtentPoint32W(dc, wt.c_str(), (int)wt.size(), &sz);
		SetTextCharacterExtra(dc, 0);
		Lbl(dc, i == 0 ? cT1 : cT2, r.left + (r.right - r.left - sz.cx) / 2, y + S(13), btn[i]);
	}
	y += S(40);
	hline(y);
	Lbl(dc, cT4, pad, y + S(10), "Domain OS Toolbox", false, false);
	// the outline
	SetDCBrushColor(dc, cLine2);
	FrameRect(dc, &rc, (HBRUSH)GetStockObject(DC_BRUSH));
}

void Refresh()
{
	g.st = core::TakeJson(dos_shell_state());
	g.opt = bridge::Opt("");
	if (g.hwnd) InvalidateRect(g.hwnd, nullptr, FALSE);
}

void Close()
{
	if (g.hwnd) DestroyWindow(g.hwnd);
}

void Click(int what)
{
	bool sysOn = g.st["sys_on"].Bool();
	switch (what)
	{
	case 0:
		if (g.st["button_enabled"].Bool(true)) dos_auto_click();
		break;
	case 1:
		// System threads was removed (owner 2026-12-09): the row is gone; an old switch still on is only turned off
		if (sysOn) bridge::OptSys(false);
		break;
	case 2:
	{
		auto open = g.open;
		Close();
		if (open) open();
		return;
	}
	case 3:
		dos_undo_everything();
		break;
	case 4:
	{
		auto ex = g.exit;
		Close();
		if (ex) ex();
		return;
	}
	default:
		return;
	}
	Refresh();
}

LRESULT CALLBACK Proc(HWND h, UINT msg, WPARAM wp, LPARAM lp)
{
	switch (msg)
	{
	case WM_PAINT:
	{
		PAINTSTRUCT ps;
		HDC dc = BeginPaint(h, &ps);
		RECT rc;
		GetClientRect(h, &rc);
		HDC mem = CreateCompatibleDC(dc);
		HBITMAP bmp = CreateCompatibleBitmap(dc, rc.right, rc.bottom);
		HGDIOBJ old = SelectObject(mem, bmp);
		Paint(mem, rc);
		BitBlt(dc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
		SelectObject(mem, old);
		DeleteObject(bmp);
		DeleteDC(mem);
		EndPaint(h, &ps);
		return 0;
	}
	case WM_ERASEBKGND:
		return 1;
	case WM_TIMER:
		Refresh();
		return 0;
	case WM_MOUSEMOVE:
	{
		POINT p{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
		int hv = -1;
		for (int i = 0; i < 5; i++)
			if (PtInRect(&g.hit[i], p)) hv = i;
		if (hv != g.hover)
		{
			g.hover = hv;
			InvalidateRect(h, nullptr, FALSE);
		}
		TRACKMOUSEEVENT t{sizeof t, TME_LEAVE, h, 0};
		TrackMouseEvent(&t);
		return 0;
	}
	case WM_MOUSELEAVE:
		g.hover = -1;
		InvalidateRect(h, nullptr, FALSE);
		return 0;
	case WM_SETCURSOR:
		SetCursor(LoadCursorW(nullptr, g.hover >= 0 ? IDC_HAND : IDC_ARROW));
		return TRUE;
	case WM_LBUTTONUP:
	{
		POINT p{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
		for (int i = 0; i < 5; i++)
			if (PtInRect(&g.hit[i], p))
			{
				Click(i);
				break;
			}
		return 0;
	}
	case WM_KEYDOWN:
		if (wp == VK_ESCAPE) Close();
		return 0;
	case WM_ACTIVATE:
		if (LOWORD(wp) == WA_INACTIVE) Close();
		return 0;
	case WM_DESTROY:
		KillTimer(h, 1);
		g.hwnd = nullptr;
		g.hover = -1;
		return 0;
	default:
		return DefWindowProcW(h, msg, wp, lp);
	}
}

} // namespace

namespace traypanel {

void Show(HWND owner, POINT at, std::function<void()> open, std::function<void()> exit)
{
	if (g.hwnd)
	{
		Close();
		return;
	}
	static bool registered = false;
	HINSTANCE inst = GetModuleHandleW(nullptr);
	if (!registered)
	{
		WNDCLASSEXW wc{};
		wc.cbSize = sizeof wc;
		wc.lpfnWndProc = Proc;
		wc.hInstance = inst;
		wc.lpszClassName = kClass;
		wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
		RegisterClassExW(&wc);
		registered = true;
	}
	LoadFonts();
	HMONITOR mon = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
	MONITORINFO mi{};
	mi.cbSize = sizeof mi;
	GetMonitorInfoW(mon, &mi);
	UINT dpi = 96;
	if (HDC sdc = GetDC(nullptr))
	{
		dpi = (UINT)GetDeviceCaps(sdc, LOGPIXELSX);
		ReleaseDC(nullptr, sdc);
	}
	if (owner) dpi = std::max<UINT>(dpi, GetDpiForWindow(owner));
	g.k = (float)dpi / 96.0f;
	g.owner = owner;
	g.open = std::move(open);
	g.exit = std::move(exit);
	MakeFonts();
	int w = S((float)kW), h = Height();
	// above and to the left of the cursor, kept inside the work area (the taskbar may be on any edge)
	int x = std::clamp((int)at.x - w + S(24), (int)mi.rcWork.left + S(8), (int)mi.rcWork.right - w - S(8));
	int y = std::clamp((int)at.y - h - S(12), (int)mi.rcWork.top + S(8), (int)mi.rcWork.bottom - h - S(8));
	// opened from Domain Dock's tray (at the top of the screen): just under that panel, never on it (owner 2026-12-05)
	if (HWND dock = FindWindowW(L"DomainDockTray", nullptr); dock && IsWindowVisible(dock))
	{
		RECT dr{};
		GetWindowRect(dock, &dr);
		if (at.x >= dr.left - S(40) && at.x <= dr.right + S(40) && at.y >= dr.top - S(80) && at.y <= dr.bottom + S(80))
		{
			x = std::clamp((int)at.x - w / 2, (int)mi.rcWork.left + S(8), (int)mi.rcWork.right - w - S(8));
			y = std::clamp((int)dr.bottom + S(6), (int)mi.rcWork.top + S(8), (int)mi.rcWork.bottom - h - S(8));
		}
	}
	g.hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, kClass, L"Domain OS Toolbox", WS_POPUP, x, y, w, h, nullptr, nullptr, inst, nullptr);
	if (!g.hwnd) return;
	int round = 2;   // DWMWCP_ROUND
	DwmSetWindowAttribute(g.hwnd, 33 /* DWMWA_WINDOW_CORNER_PREFERENCE */, &round, sizeof round);
	g.st = core::TakeJson(dos_shell_state());
	g.opt = bridge::Opt("");
	SetTimer(g.hwnd, 1, 500, nullptr);
	ShowWindow(g.hwnd, SW_SHOW);
	SetForegroundWindow(g.hwnd);
}

#ifdef DOS_UI_SHOT
bool RenderTo(const char* path, float scale, bool working)
{
	LoadFonts();
	g.k = scale;
	MakeFonts();
	g.st = core::TakeJson(dos_shell_state());
	g.opt = bridge::Opt("");
	if (working)
		g.st = json::Parse(R"J({"on":true,"sys_on":true,"state":2,"version":"1.17.6","game_exe":"cs2.exe","applied_age_s":761,"threads":9,"button_enabled":true})J");
	int w = S((float)kW), h = Height();
	HDC screen = GetDC(nullptr);
	HDC mem = CreateCompatibleDC(screen);
	BITMAPINFO bi{};
	bi.bmiHeader.biSize = sizeof bi.bmiHeader;
	bi.bmiHeader.biWidth = w;
	bi.bmiHeader.biHeight = -h;
	bi.bmiHeader.biPlanes = 1;
	bi.bmiHeader.biBitCount = 24;
	void* bits = nullptr;
	HBITMAP bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
	ReleaseDC(nullptr, screen);
	if (!bmp) return false;
	HGDIOBJ old = SelectObject(mem, bmp);
	Paint(mem, RECT{0, 0, w, h});
	GdiFlush();
	int stride = (w * 3 + 3) & ~3;
	BITMAPFILEHEADER fh{};
	fh.bfType = 0x4D42;
	fh.bfOffBits = sizeof fh + sizeof bi.bmiHeader;
	fh.bfSize = fh.bfOffBits + (DWORD)(stride * h);
	FILE* fp = fopen(path, "wb");
	bool ok = fp != nullptr;
	if (fp)
	{
		fwrite(&fh, sizeof fh, 1, fp);
		fwrite(&bi.bmiHeader, sizeof bi.bmiHeader, 1, fp);
		fwrite(bits, 1, (size_t)(stride * h), fp);
		fclose(fp);
	}
	SelectObject(mem, old);
	DeleteObject(bmp);
	DeleteDC(mem);
	return ok;
}
#endif

} // namespace traypanel
