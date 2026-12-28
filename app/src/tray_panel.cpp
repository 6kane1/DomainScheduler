#include "tray_panel.h"

#include <dwmapi.h>
#include <windowsx.h>

#include <math.h>
#include <stdlib.h>
#include <string.h>

#include <algorithm>
#include <cmath>
#include <string>
#include <vector>

#include "core.h"
#include "core_bridge.h"
#include "dos_core.h"
#include "json.h"
#include "light_cpu.h"
#include "ui.h"

#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunused-function"
#define STBTT_STATIC
#define STB_TRUETYPE_IMPLEMENTATION
#define STBTT_assert(x) ((void)0)
#define STBTT_malloc(n, u) ((void)(u), malloc(n))
#define STBTT_free(p, u) ((void)(u), free(p))
namespace traystb {   // apart from the names ImGui declares itself
#include "imstb_truetype.h"
}
#pragma clang diagnostic pop
using namespace traystb;

namespace {

const wchar_t* kClass = L"DosTrayPanel";
// 28.12.2026, the look of the window: the light of the site (a still picture, computed once when the panel opens), white
// text, square buttons. Everything is drawn into a 32 bit picture; shapes are smoothed here, GDI cannot do it.
const COLORREF cT1 = RGB(255, 255, 255), cT2 = RGB(220, 220, 226), cT3 = RGB(198, 198, 206), cInk = RGB(8, 8, 10), cWarn = RGB(240, 198, 116);

/// The picture the panel is drawn into.
struct Canvas {
	HDC dc = nullptr;
	HBITMAP bmp = nullptr;
	HGDIOBJ old = nullptr;
	uint32_t* px = nullptr;
	int w = 0, h = 0;
	Canvas(int w_, int h_) : w(w_), h(h_)
	{
		HDC screen = GetDC(nullptr);
		dc = CreateCompatibleDC(screen);
		BITMAPINFO bi{};
		bi.bmiHeader.biSize = sizeof bi.bmiHeader;
		bi.bmiHeader.biWidth = w;
		bi.bmiHeader.biHeight = -h;
		bi.bmiHeader.biPlanes = 1;
		bi.bmiHeader.biBitCount = 32;
		bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, (void**)&px, nullptr, 0);
		ReleaseDC(nullptr, screen);
		if (bmp) old = SelectObject(dc, bmp);
	}
	~Canvas()
	{
		if (old) SelectObject(dc, old);
		if (bmp) DeleteObject(bmp);
		if (dc) DeleteDC(dc);
	}
	Canvas(const Canvas&) = delete;
	Canvas& operator=(const Canvas&) = delete;
	bool Ok() const { return px != nullptr; }
	void Mix(int x, int y, COLORREF c, float a)
	{
		if (x < 0 || y < 0 || x >= w || y >= h || a <= 0) return;
		uint32_t& p = px[y * w + x];
		auto ch = [a](int was, int now) { return (uint32_t)std::clamp((int)std::lround(was + (now - was) * a), 0, 255); };
		p = ch((p >> 16) & 255, GetRValue(c)) << 16 | ch((p >> 8) & 255, GetGValue(c)) << 8 | ch(p & 255, GetBValue(c));
	}
	/// A rectangle with round corners, filled, or its outline when `line` > 0.
	void Round(float x0, float y0, float x1, float y1, float r, COLORREF c, float a, float line = 0)
	{
		GdiFlush();
		const float cx = (x0 + x1) / 2, cy = (y0 + y1) / 2, hx = (x1 - x0) / 2 - r, hy = (y1 - y0) / 2 - r;
		for (int y = (int)y0 - 1; y <= (int)y1 + 1; y++)
			for (int x = (int)x0 - 1; x <= (int)x1 + 1; x++)
			{
				const float qx = std::fabs(x + .5f - cx) - hx, qy = std::fabs(y + .5f - cy) - hy;
				const float d = std::hypot(std::max(qx, 0.0f), std::max(qy, 0.0f)) + std::min(std::max(qx, qy), 0.0f) - r;
				float k = std::clamp(.5f - d, 0.0f, 1.0f);
				if (line > 0) k -= std::clamp(.5f - (d + line), 0.0f, 1.0f);
				Mix(x, y, c, a * k);
			}
	}
	/// A square on its corner: a part of the project mark.
	void Diamond(float cx, float cy, float q, COLORREF c, float line)
	{
		GdiFlush();
		for (int y = (int)(cy - q) - 1; y <= (int)(cy + q) + 1; y++)
			for (int x = (int)(cx - q) - 1; x <= (int)(cx + q) + 1; x++)
			{
				const float d = (std::fabs(x + .5f - cx) + std::fabs(y + .5f - cy) - q) * .7071f;
				float k = std::clamp(.5f - d, 0.0f, 1.0f);
				if (line > 0) k -= std::clamp(.5f - (d + line), 0.0f, 1.0f);
				Mix(x, y, c, k);
			}
	}
};

struct Panel {
	HWND hwnd = nullptr, owner = nullptr;
	float k = 1;            // DPI scale
	int hover = -1;         // 0 game row, 1 system row, 2 open, 3 put back, 4 exit
	json::Value st, opt;
	std::function<void()> open, exit;
	std::vector<uint32_t> light;   // the background of this size
	int lightW = 0, lightH = 0;
	RECT hit[5]{};
};
Panel g;
bool g_fonts = false;

int S(float v) { return (int)std::lround(v * g.k); }

// The letters come from the same rasteriser and the same font files as in the window. GDI fits small letters to the pixel
// grid and spoils their shape (owner 28.12.2026: "the font in the tray is awful").
stbtt_fontinfo g_face[4];
bool g_faceOk[4]{};

void LoadFonts()
{
	if (g_fonts) return;
	g_fonts = true;
	HMODULE m = GetModuleHandleW(nullptr);
	int i = 0;
	for (const wchar_t* name : {L"GOLOS_REGULAR", L"GOLOS_MEDIUM", L"GOLOS_SEMIBOLD", L"MONO_REGULAR"})
	{
		HRSRC r = FindResourceW(m, name, MAKEINTRESOURCEW(10));
		HGLOBAL gl = r ? LoadResource(m, r) : nullptr;
		const auto* data = gl ? (const unsigned char*)LockResource(gl) : nullptr;
		if (data) g_faceOk[i] = stbtt_InitFont(&g_face[i], data, stbtt_GetFontOffsetForIndex(data, 0)) != 0;
		i++;
	}
}

/// A face and its size (em) in units of 96 DPI.
struct Type { int face; float em; };
constexpr Type kBig{2, 34}, kName{2, 15}, kUi{1, 14}, kSmall{0, 13}, kMono{3, 12};

std::vector<int> Codes(const std::wstring& s)
{
	std::vector<int> v;
	for (size_t i = 0; i < s.size(); i++)
	{
		int c = s[i];
		if (c >= 0xD800 && c < 0xDC00 && i + 1 < s.size()) c = 0x10000 + ((c - 0xD800) << 10) + (s[++i] - 0xDC00);
		v.push_back(c);
	}
	return v;
}

float Advance(const Type& t, int code)
{
	int adv = 0, lsb = 0;
	stbtt_GetCodepointHMetrics(&g_face[t.face], code, &adv, &lsb);
	return (float)adv * stbtt_ScaleForMappingEmToPixels(&g_face[t.face], t.em * g.k);
}

float WidthF(const Type& t, const std::vector<int>& v)
{
	float w = 0;
	if (g_faceOk[t.face])
		for (int c : v) w += Advance(t, c);
	return w;
}

int Width(const Type& t, const std::wstring& s) { return (int)std::ceil(WidthF(t, Codes(s))); }

/// One line at x, y (the top); maxW > 0 cuts it with an ellipsis. Returns its width.
int Text(Canvas& cv, const Type& t, COLORREF c, int x, int y, const std::wstring& s, int maxW = 0)
{
	if (!g_faceOk[t.face]) return 0;
	const stbtt_fontinfo& f = g_face[t.face];
	std::vector<int> v = Codes(s);
	if (maxW > 0 && WidthF(t, v) > (float)maxW)
	{
		const float dots = Advance(t, 0x2026);
		while (!v.empty() && WidthF(t, v) + dots > (float)maxW) v.pop_back();
		v.push_back(0x2026);
	}
	int asc = 0, desc = 0, gap = 0;
	stbtt_GetFontVMetrics(&f, &asc, &desc, &gap);
	const float scale = stbtt_ScaleForMappingEmToPixels(&f, t.em * g.k);
	const int base = y + (int)std::lround((float)asc * scale);
	float at = (float)x;
	std::vector<unsigned char> mask;
	for (int code : v)
	{
		const int ix = (int)std::floor(at);
		int x0, y0, x1, y1;
		stbtt_GetCodepointBitmapBoxSubpixel(&f, code, scale, scale, at - (float)ix, 0, &x0, &y0, &x1, &y1);
		const int gw = x1 - x0, gh = y1 - y0;
		if (gw > 0 && gh > 0)
		{
			mask.assign((size_t)gw * gh, 0);
			stbtt_MakeCodepointBitmapSubpixel(&f, mask.data(), gw, gh, gw, scale, scale, at - (float)ix, 0, code);
			for (int j = 0; j < gh; j++)
				for (int i = 0; i < gw; i++) cv.Mix(ix + x0 + i, base + y0 + j, c, (float)mask[(size_t)j * gw + i] / 255.0f);
		}
		at += Advance(t, code);
	}
	return (int)std::ceil(at - (float)x);
}

void Background(Canvas& c)
{
	if (g.lightW != c.w || g.lightH != c.h)
	{
		// a quarter of the size is enough for a soft light; stretched by hand, linear
		const int q = 4, lw = c.w / q + 2, lh = c.h / q + 2;
		std::vector<float> small((size_t)lw * lh * 3);
		for (int y = 0; y < lh; y++)
			for (int x = 0; x < lw; x++) lightcpu::At((float)x * q / c.w, 1 - (float)y * q / c.h, (float)c.w / c.h, 71, .3f, 0, &small[((size_t)y * lw + x) * 3]);
		g.light.resize((size_t)c.w * c.h);
		for (int y = 0; y < c.h; y++)
			for (int x = 0; x < c.w; x++)
			{
				const int ix = x / q, iy = y / q;
				const float fx = (float)(x % q) / q, fy = (float)(y % q) / q;
				uint32_t p = 0;
				for (int k = 0; k < 3; k++)
				{
					const float *a = &small[((size_t)iy * lw + ix) * 3 + k], *b = a + (size_t)lw * 3;
					const float v = (a[0] * (1 - fx) + a[3] * fx) * (1 - fy) + (b[0] * (1 - fx) + b[3] * fx) * fy;
					p = p << 8 | (uint32_t)std::clamp((int)std::lround(v * 255 + (lightcpu::Hash((float)x, (float)y) - .5f)), 0, 255);
				}
				g.light[(size_t)y * c.w + x] = p;
			}
		g.lightW = c.w, g.lightH = c.h;
	}
	memcpy(c.px, g.light.data(), g.light.size() * 4);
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

const int kW = 340;
int Height() { return S(60 + 118 + 66 + 66 + 52); }

void Paint(Canvas& c)
{
	Background(c);
	const int W = c.w, pad = S(20);
	const bool on = g.st["on"].Bool(), working = g.st["state"].Int() == 2, waiting = g.st["state"].Int() == 1;
	auto hline = [&](int yy) { c.Round(0, (float)yy, (float)W, (float)yy + 1, 0, cT1, .16f); };
	// ---- the name
	c.Round(0, 0, (float)W, (float)S(60), 0, cInk, .5f);
	{
		const float q = 4.1f * g.k, d = 5.6f * g.k, cx = pad + 10 * g.k, cy = 30 * g.k;
		c.Diamond(cx, cy - d, q, cT1, 1.4f * g.k);
		c.Diamond(cx + d, cy, q, cT1, 0);
		c.Diamond(cx, cy + d, q, cT1, 1.4f * g.k);
		c.Diamond(cx - d, cy, q, cT1, 1.4f * g.k);
	}
	const int nx = pad + S(30), nw = Text(c, kName, cT1, nx, S(20), L"Toolbox");
	Text(c, kMono, cT3, nx + nw + S(10), S(23), ui::Wide(g.st["version"].Str()));
	hline(S(60));
	// ---- the state in one word, and what it means
	int y = S(60);
	const std::string game = g.st["game_exe"].Str(), why = g.opt["why"].Str();
	Text(c, kBig, cT1, pad - S(1), y + S(16), ui::Wide(working ? L::T("Working") : waiting || on ? L::T("Waiting") : L::T("Off")), W - 2 * pad);
	const std::string sub = on && !why.empty() ? why : working ? game : on ? L::T("Start the game and keep it in front") : L::T("Press Turn on, then start the game");
	Text(c, kSmall, on && !why.empty() ? cWarn : cT2, pad, y + S(62), ui::Wide(sub), W - 2 * pad);
	{
		int x = pad;
		const std::pair<std::string, std::string> facts[2] = {{L::T("Running"), working ? Elapsed(g.st["applied_age_s"].Num(-1)) : std::string("\xE2\x80\x94")}, {L::T("Threads"), std::to_string(working ? g.st["threads"].Int() : 0)}};
		for (const auto& [k, v] : facts)
		{
			x += Text(c, kSmall, cT3, x, y + S(86), ui::Wide(k)) + S(7);
			x += Text(c, kUi, cT1, x, y + S(85), ui::Wide(v)) + S(22);
		}
	}
	y += S(118);
	hline(y);
	// ---- Game threads (System threads was removed by the owner on 2026-12-09)
	g.hit[0] = RECT{0, y + 1, W, y + S(66)};
	g.hit[1] = RECT{};
	if (g.hover == 0) c.Round(0, (float)y + 1, (float)W, (float)(y + S(66)), 0, cT1, .08f);
	Text(c, kUi, cT1, pad, y + S(13), ui::Wide(L::T("Game threads")));
	Text(c, kSmall, cT2, pad, y + S(34), ui::Wide(L::T("By the game's profile")), W - 2 * pad - S(56));
	{
		const float x1 = (float)(W - pad), x0 = x1 - 42 * g.k, y0 = (float)(y + S(22)), y1 = y0 + 22 * g.k, r = 11 * g.k;
		c.Round(x0, y0, x1, y1, r, on ? cT1 : cInk, on ? 1.0f : .5f);
		if (!on) c.Round(x0, y0, x1, y1, r, cT1, .6f, 1.3f * g.k);
		const float kx = on ? x1 - r : x0 + r, kr = 6.5f * g.k;
		c.Round(kx - kr, y0 + r - kr, kx + kr, y0 + r + kr, kr, on ? cInk : cT3, 1);
	}
	y += S(66);
	hline(y);
	// ---- open, put back
	const std::wstring open = ui::Wide(L::T("Open")), undo = ui::Wide(L::T("Undo everything")), exit = ui::Wide(L::T("Exit"));
	const int top = y + S(14), h = S(38), split = pad + (W - 2 * pad - S(10)) * 2 / 5;
	g.hit[2] = RECT{pad, top, split, top + h};
	g.hit[3] = RECT{split + S(10), top, W - pad, top + h};
	auto button = [&](const RECT& r, const std::wstring& t, bool main, bool hov) {
		if (main) c.Round((float)r.left, (float)r.top, (float)r.right, (float)r.bottom, 0, cT1, hov ? .86f : 1.0f);
		else
		{
			c.Round((float)r.left, (float)r.top, (float)r.right, (float)r.bottom, 0, hov ? cT1 : cInk, hov ? .14f : .4f);
			c.Round((float)r.left, (float)r.top, (float)r.right, (float)r.bottom, 0, cT1, hov ? 1.0f : .55f, std::max(1.0f, std::round(g.k)));
		}
		Text(c, kUi, main ? cInk : cT1, r.left + (r.right - r.left - Width(kUi, t)) / 2, r.top + S(10), t);
	};
	button(g.hit[2], open, true, g.hover == 2);
	button(g.hit[3], undo, false, g.hover == 3);
	y += S(66);
	hline(y);
	// ---- exit
	g.hit[4] = RECT{0, y + 1, W, c.h};
	if (g.hover == 4) c.Round(0, (float)y + 1, (float)W, (float)c.h, 0, cT1, .08f);
	Text(c, kUi, g.hover == 4 ? cT1 : cT2, pad, y + S(17), exit);
	GdiFlush();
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
		Canvas c(rc.right, rc.bottom);
		if (c.Ok())
		{
			Paint(c);
			BitBlt(dc, 0, 0, c.w, c.h, c.dc, 0, 0, SRCCOPY);
		}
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

void Hide() { Close(); }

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
	int w = S((float)kW), h = Height();
	// above and to the left of the cursor, kept inside the work area (the taskbar may be on any edge)
	int x = std::clamp((int)at.x - w + S(24), (int)mi.rcWork.left + S(8), (int)mi.rcWork.right - w - S(8));
	int y = std::clamp((int)at.y - h - S(12), (int)mi.rcWork.top + S(8), (int)mi.rcWork.bottom - h - S(8));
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
	g.st = core::TakeJson(dos_shell_state());
	g.opt = bridge::Opt("");
	if (working)
		g.st = json::Parse(R"J({"on":true,"sys_on":true,"state":2,"version":"2.2.0","game_exe":"cs2.exe","applied_age_s":761,"threads":9,"button_enabled":true})J");
	int w = S((float)kW), h = Height();
	Canvas c(w, h);
	if (!c.Ok()) return false;
	Paint(c);
	BITMAPFILEHEADER fh{};
	BITMAPINFOHEADER bh{};
	bh.biSize = sizeof bh;
	bh.biWidth = w;
	bh.biHeight = -h;
	bh.biPlanes = 1;
	bh.biBitCount = 32;
	fh.bfType = 0x4D42;
	fh.bfOffBits = sizeof fh + sizeof bh;
	fh.bfSize = fh.bfOffBits + (DWORD)(w * h * 4);
	FILE* fp = fopen(path, "wb");
	bool ok = fp != nullptr;
	if (fp)
	{
		fwrite(&fh, sizeof fh, 1, fp);
		fwrite(&bh, sizeof bh, 1, fp);
		fwrite(c.px, 4, (size_t)w * h, fp);
		fclose(fp);
	}
	return ok;
}
#endif

} // namespace traypanel
