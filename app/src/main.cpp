// Program.cs + the window part of App.xaml.cs: the Win32 window with our own chrome, Direct3D 11 + Dear ImGui,
// the tray, the error popup and the on-demand render loop. Start-up logic (single instance, switches, the long-lived
// objects) is the core's (dos_app_start). Owner: app shell.
//
// Rendering is on demand: the loop blocks in MsgWaitForMultipleObjects until input, a timer a widget asked for
// (app::WakeIn), the Show event or a change of the core's state version; nothing is drawn while the window is
// hidden in the tray or minimized.
//
// Like the C# app (RenderOptions.ProcessRenderMode = RenderMode.SoftwareOnly) the window never uses the graphics
// card: Direct3D 11 runs on WARP, the software rasterizer. Only when WARP cannot be created the hardware device is
// tried, so the window still opens.
#include <windows.h>

#include <d3d11.h>
#include <dwmapi.h>
#include <dxgi.h>
#include <shellapi.h>
#include <windowsx.h>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <cmath>
#include <memory>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#include "app.h"
#include "chrome.h"
#include "core.h"
#include "error_popup.h"
#include "imgui.h"
#include "imgui_impl_dx11.h"
#include "imgui_impl_win32.h"
#include "shell.h"
#include "theme.h"
#include "tray.h"
#include "tray_panel.h"
#include "ui.h"

extern IMGUI_IMPL_API LRESULT ImGui_ImplWin32_WndProcHandler(HWND hWnd, UINT msg, WPARAM wParam, LPARAM lParam);

void DrawLock(HWND hwnd);   // lock.cpp (2.1.0-test38)
void StartWinKeyRelay();   // winkey_relay.cpp (2.1.0-test43)
void StartTrayRelay();   // tray_relay.cpp (2.1.0-test52)

namespace {

constexpr UINT WM_APP_REDRAW = WM_APP + 40;

HWND g_hwnd = nullptr;
ID3D11Device* g_dev = nullptr;
ID3D11DeviceContext* g_ctx = nullptr;
IDXGISwapChain* g_swap = nullptr;
ID3D11RenderTargetView* g_rtv = nullptr;
bool g_warp = false;
bool g_quit = false;
bool g_inSizeMove = false;
int g_frames = 0;                 // frames still to draw (ImGui settles hover / layout over a couple of frames)
double g_wakeAt = 0;              // app::Now() of the earliest WakeIn, 0 = none
LARGE_INTEGER g_freq{}, g_t0{};
std::unique_ptr<Shell> g_shell;
std::unique_ptr<Tray> g_tray;
std::unique_ptr<ErrorPopup> g_errors;

void CreateRtv()
{
	ID3D11Texture2D* back = nullptr;
	if (SUCCEEDED(g_swap->GetBuffer(0, IID_PPV_ARGS(&back))) && back)
	{
		g_dev->CreateRenderTargetView(back, nullptr, &g_rtv);
		back->Release();
	}
}

void ReleaseRtv()
{
	if (g_rtv)
	{
		g_rtv->Release();
		g_rtv = nullptr;
	}
}

bool TryDevice(D3D_DRIVER_TYPE type, bool flip)
{
	DXGI_SWAP_CHAIN_DESC sd{};
	sd.BufferCount = 2;
	sd.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
	sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
	sd.OutputWindow = g_hwnd;
	sd.SampleDesc.Count = 1;
	sd.Windowed = TRUE;
	sd.SwapEffect = flip ? DXGI_SWAP_EFFECT_FLIP_DISCARD : DXGI_SWAP_EFFECT_DISCARD;
	if (!flip) sd.BufferCount = 1;
	const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0};
	D3D_FEATURE_LEVEL got;
	HRESULT hr = D3D11CreateDeviceAndSwapChain(nullptr, type, nullptr, 0, levels, 3, D3D11_SDK_VERSION, &sd, &g_swap, &g_dev, &got, &g_ctx);
	return SUCCEEDED(hr) && g_swap && g_dev && g_ctx;
}

bool CreateDevice()
{
	// WARP first (the C# window renders in software); flip model on Windows 10+, blt model where flip is missing.
	const D3D_DRIVER_TYPE order[] = {D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE};
	for (D3D_DRIVER_TYPE t : order)
		for (bool flip : {true, false})
			if (TryDevice(t, flip))
			{
				g_warp = t == D3D_DRIVER_TYPE_WARP;
				if (IDXGIDevice* dxgi = nullptr; SUCCEEDED(g_dev->QueryInterface(IID_PPV_ARGS(&dxgi))) && dxgi)
				{
					IDXGIAdapter* ad = nullptr;
					if (SUCCEEDED(dxgi->GetAdapter(&ad)) && ad)
					{
						IDXGIFactory* f = nullptr;
						if (SUCCEEDED(ad->GetParent(IID_PPV_ARGS(&f))) && f)
						{
							f->MakeWindowAssociation(g_hwnd, DXGI_MWA_NO_ALT_ENTER);
							f->Release();
						}
						ad->Release();
					}
					dxgi->Release();
				}
				CreateRtv();
				return true;
			}
	return false;
}

void Cleanup()
{
	ReleaseRtv();
	if (g_swap) g_swap->Release();
	if (g_ctx) g_ctx->Release();
	if (g_dev) g_dev->Release();
	g_swap = nullptr;
	g_ctx = nullptr;
	g_dev = nullptr;
}

static bool g_locked = false;   // 2.1.0-test38: not Domain OS, the lock screen only (lock.cpp)

void Render()
{
	if (!g_dev || !g_rtv) return;
	ImGui_ImplDX11_NewFrame();
	ImGui_ImplWin32_NewFrame();
	ImGui::NewFrame();
	if (g_locked) DrawLock(g_hwnd);
	else if (g_shell) g_shell->Draw();
	ImGui::Render();
	const float clear[4] = {6 / 255.0f, 6 / 255.0f, 8 / 255.0f, 1.0f};   // Bg
	g_ctx->OMSetRenderTargets(1, &g_rtv, nullptr);
	g_ctx->ClearRenderTargetView(g_rtv, clear);
	ImGui_ImplDX11_RenderDrawData(ImGui::GetDrawData());
	g_swap->Present(1, 0);
	// A text box keeps its caret blinking (the WPF caret blinks too).
	if (ImGui::GetIO().WantTextInput) app::WakeIn(530);
}

// Domain Dock (runs without elevation) asks Toolbox to show itself on the dock page. Windows keeps an unelevated program
// from sending messages to an elevated window, so Toolbox lets exactly these through: this one registered message and
// WM_CLOSE / WM_SYSCOMMAND (close, minimize, restore from the dock). "--page dock" on the command line does the same.
static UINT g_openMsg = 0;
static bool ArgPageDock()
{
	int n = 0; bool dock = false;
	LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &n);
	for (int i = 1; argv && i + 1 < n; i++) if (!_wcsicmp(argv[i], L"--page") && !_wcsicmp(argv[i + 1], L"dock")) dock = true;
	if (argv) LocalFree(argv);
	return dock;
}

std::string ArgsJson()
{
	int n = 0;
	LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &n);
	std::string j = "[";
	for (int i = 1; argv && i < n; i++)
	{
		if (i > 1) j += ",";
		j += json::Quote(ui::Utf8(argv[i]));
	}
	if (argv) LocalFree(argv);
	return j + "]";
}

void OnCore()
{
	if (!g_shell) return;
	g_shell->OnCoreChanged();
	json::Value errs = core::TakeJson(dos_log_take_errors());
	for (const auto& e : errs.Arr())
		if (g_errors) g_errors->OnError(ErrorPopup::Entry{e["t"].Str(), e["msg"].Str()});
	json::Value notes = core::TakeJson(dos_tray_take());
	for (const auto& n : notes.Arr())
	{
		if (!g_tray) break;
		if (n["kind"].Str() == "error") g_tray->Notice(n["text"].Str());
		else g_tray->Info(n["text"].Str());
	}
	g_shell->Refresh();   // the Optimizer's Evaluate / Auto.Changed -> Shell.Refresh
}

float WindowScale(HWND h)
{
	UINT d = GetDpiForWindow(h);
	return d ? d / 96.0f : 1.0f;
}

// Every program's tray window is asked to add its icon again: top-level windows by the broadcast, message-only windows
// (GearUP, the NVIDIA tray of NVDisplay.Container) one by one, since no broadcast reaches them. Explorer's are left out.
static void AskTrayWindows()
{
	UINT tc = RegisterWindowMessageW(L"TaskbarCreated");
	PostMessageW(HWND_BROADCAST, tc, 0, 0);
	DWORD exPid = 0; if (HWND sh = GetShellWindow()) GetWindowThreadProcessId(sh, &exPid);
	for (HWND t = nullptr; (t = FindWindowExW(HWND_MESSAGE, t, nullptr, nullptr)) != nullptr; )
	{
		DWORD p = 0; GetWindowThreadProcessId(t, &p);
		if (p && p != exPid && p != GetCurrentProcessId()) PostMessageW(t, tc, 0, 0);
	}
}
constexpr UINT_PTR kTrayAgainTimer = 79;
constexpr UINT_PTR kTrayHostTimer = 77;
static HWND g_lastTrayHost = nullptr;
static int g_trayHostTicks = 0;
static void CheckTrayHost()
{
	HWND h = FindWindowW(L"Shell_TrayWnd", L"DomainDockTrayHost");
	if (h && h != g_lastTrayHost)
	{
		// 2.1.0-test56 (owner: "the NVIDIA panel is missing from the tray again"): the dock's own request reaches elevated
		// and system programs only through Toolbox, and Toolbox may start after the dock; so here message-only windows
		// are asked too, and once more 15 s later for programs that were still starting
		AskTrayWindows();
		SetTimer(g_hwnd, kTrayAgainTimer, 15000, nullptr);
		core::Log("Domain Dock tray found: programs running as administrator or system are asked to add their icons again", core::Sev::Info);
	}
	g_lastTrayHost = h;
}

LRESULT CALLBACK WndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
	if (msg == WM_TIMER && wp == kTrayAgainTimer) { KillTimer(hwnd, kTrayAgainTimer); AskTrayWindows(); return 0; }
	if (msg == WM_TIMER && wp == kTrayHostTimer)
	{
		CheckTrayHost();
		if (++g_trayHostTicks == 100) SetTimer(hwnd, kTrayHostTimer, 30000, nullptr);   // after 5 minutes: twice a minute
		return 0;
	}
	if (g_tray && g_tray->Handle(msg, wp, lp)) return 0;
	if (g_openMsg && msg == g_openMsg && wp == 5)
	{
		// 2.1.0-test54: Domain Dock asks the tray programs whose tray window is message-only (GearUP, NVIDIA) to add their
		// icons again; the dock cannot post to elevated or system ones, Toolbox (elevated) can
		AskTrayWindows();
		return 1;
	}
	if (g_openMsg && msg == g_openMsg && wp == 4)
	{
		// 2.1.0-test52 (dock audit 22): a click on the dock icon of an elevated window that is in front: Windows does not let
		// the unelevated dock minimize it, Toolbox does (a visible top-level window only, nothing else)
		HWND t = (HWND)lp;
		if (IsWindow(t) && IsWindowVisible(t) && GetAncestor(t, GA_ROOT) == t && !IsIconic(t)) ShowWindowAsync(t, SW_MINIMIZE);
		return 1;
	}
	if (g_openMsg && msg == g_openMsg && wp == 3)
	{
		// 2.1.0-test52: Domain Dock's tray learned an icon of an elevated program from a change only (its version and
		// click message unknown): that one window is asked to add its icon again ("taskbar created" for it alone)
		HWND t = (HWND)lp;
		if (IsWindow(t)) PostMessageW(t, RegisterWindowMessageW(L"TaskbarCreated"), 0, 0);
		return 1;
	}
	if (g_openMsg && msg == g_openMsg && wp == 2)
	{
		// Domain Dock's tray asks: programs running as administrator (GearUP...) do not hear its "taskbar created"
		// request (Windows blocks it from an unelevated program); Toolbox is elevated, so it passes the request on
		PostMessageW(HWND_BROADCAST, RegisterWindowMessageW(L"TaskbarCreated"), 0, 0);
		return 1;
	}
	if (g_openMsg && msg == g_openMsg)
	{
		app::ShowWindow();
		if (wp == 1 && g_shell) g_shell->OpenDockPage();   // the Domain Dock page
		SetForegroundWindow(hwnd);
		return 1;
	}
	switch (msg)
	{
	case WM_NCCALCSIZE:
		if (wp) return 0;   // the whole window is client area: the title bar is ours (WindowChrome)
		break;
	case WM_NCACTIVATE:
		return DefWindowProcW(hwnd, msg, wp, -1);   // no system frame repaint over our content
	case WM_NCHITTEST:
	{
		POINT pt{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
		ScreenToClient(hwnd, &pt);
		float cap = g_shell ? g_shell->CaptionPx() : ui::S(g_locked ? 44.0f : chrome::CaptionHeight);
		return chrome::HitTest(hwnd, pt, cap, IsZoomed(hwnd) != FALSE);
	}
	case WM_GETMINMAXINFO:
	{
		auto* mm = (MINMAXINFO*)lp;
		ImVec2 mn = g_shell ? g_shell->MinSizeDip() : g_locked ? ImVec2(760, 460) : ImVec2(1180, 700);
		float s = WindowScale(hwnd);
		mm->ptMinTrackSize.x = (LONG)std::lround(mn.x * s);
		mm->ptMinTrackSize.y = (LONG)std::lround(mn.y * s);
		return 0;
	}
	case WM_DPICHANGED:
	{
		ui::SetDpi(HIWORD(wp) / 96.0f);
		ui::ScaleStyle();
		const RECT* r = (const RECT*)lp;
		SetWindowPos(hwnd, nullptr, r->left, r->top, r->right - r->left, r->bottom - r->top, SWP_NOZORDER | SWP_NOACTIVATE);
		g_frames = 3;
		return 0;
	}
	case WM_SIZE:
		if (g_swap && wp != SIZE_MINIMIZED)
		{
			ReleaseRtv();
			g_swap->ResizeBuffers(0, (UINT)LOWORD(lp), (UINT)HIWORD(lp), DXGI_FORMAT_UNKNOWN, 0);
			CreateRtv();
		}
		if (g_shell && (wp == SIZE_MINIMIZED || wp == SIZE_RESTORED || wp == SIZE_MAXIMIZED)) g_shell->OnWindowState();
		g_frames = std::max(g_frames, 2);
		if (g_inSizeMove && app::OnScreen()) Render();   // the resize loop is modal: draw from here
		return 0;
	case WM_ENTERSIZEMOVE:
		g_inSizeMove = true;
		break;
	case WM_EXITSIZEMOVE:
		g_inSizeMove = false;
		g_frames = std::max(g_frames, 2);
		break;
	case WM_PAINT:
	{
		PAINTSTRUCT ps;
		BeginPaint(hwnd, &ps);
		EndPaint(hwnd, &ps);
		g_frames = std::max(g_frames, 1);
		if (g_inSizeMove) Render();
		return 0;
	}
	case WM_ERASEBKGND:
		return 1;
	case WM_SHOWWINDOW:
		PostMessageW(hwnd, WM_APP_REDRAW, 1, 0);
		break;
	case WM_APP_REDRAW:
		if (wp == 1 && g_shell) g_shell->OnWindowState();
		g_frames = std::max(g_frames, 2);
		return 0;
	case WM_CLOSE:
		if (g_locked) { g_quit = true; PostQuitMessage(0); return 0; }   // nothing runs behind the lock screen
		// OnClosing: cancelled; the window goes to the tray.
		if (g_shell) g_shell->SaveGeometry();
		ShowWindow(hwnd, SW_HIDE);
		if (g_shell) g_shell->OnWindowState();
		return 0;
	case WM_QUERYENDSESSION:
		app::ExitApp();   // SessionEnding
		return TRUE;
	case WM_ENDSESSION:
		if (wp) g_quit = true;
		return 0;
	case WM_MOUSEWHEEL:
	{
		// The WPF ScrollViewer moves 48 DIP per notch (3 lines of 16); ImGui moves 5 lines of its font: scale it.
		float notch = (float)GET_WHEEL_DELTA_WPARAM(wp) / (float)WHEEL_DELTA;
		float fontPx = ui::FontPx(ui::Face::Ui, ui::FsBody);
		ImGui::GetIO().AddMouseWheelEvent(0.0f, notch * (48.0f * ui::Dpi()) / std::max(1.0f, 5.0f * fontPx));
		g_frames = std::max(g_frames, 2);
		return 0;
	}
	case WM_DESTROY:
		g_quit = true;
		return 0;
	default:
		break;
	}
	if (ImGui::GetCurrentContext() != nullptr && ImGui_ImplWin32_WndProcHandler(hwnd, msg, wp, lp)) return 1;
	return DefWindowProcW(hwnd, msg, wp, lp);
}

bool IsInput(UINT m)
{
	return (m >= WM_MOUSEFIRST && m <= WM_MOUSELAST) || (m >= WM_KEYFIRST && m <= WM_KEYLAST) || m == WM_MOUSELEAVE ||
	       m == WM_NCMOUSEMOVE || m == WM_NCMOUSELEAVE || m == WM_SETFOCUS || m == WM_KILLFOCUS || m == WM_CHAR || m == WM_ACTIVATE;
}

} // namespace

// ================================================================ app services

namespace app {

HWND Hwnd() { return g_hwnd; }
ID3D11Device* Device() { return g_dev; }

void Redraw()
{
	if (g_hwnd) PostMessageW(g_hwnd, WM_APP_REDRAW, 0, 0);
}

double Now()
{
	LARGE_INTEGER t;
	QueryPerformanceCounter(&t);
	return (double)(t.QuadPart - g_t0.QuadPart) / (double)g_freq.QuadPart;
}

void WakeIn(int ms)
{
	double at = Now() + std::max(0, ms) / 1000.0;
	if (g_wakeAt == 0 || at < g_wakeAt) g_wakeAt = at;
}

#ifdef DOS_UI_SHOT
bool OnScreen() { return true; }
#else
// 1.17.5: a window that another window covers completely (a game in full screen or borderless) is not on screen
// either. Windows still calls it visible, and every frame of it was rasterized in software on all cores once a
// second while the game ran. The answer is cached for a quarter of a second; when unsure the window counts as seen.
static bool Covered()
{
	static double at = -1;
	static bool covered = false;
	double now = app::Now();
	if (at >= 0 && now - at < 0.25) return covered;
	at = now;
	covered = false;
	RECT me;
	if (!GetWindowRect(g_hwnd, &me) || me.right <= me.left || me.bottom <= me.top) return false;
	if (GetForegroundWindow() == g_hwnd) return false;
	int steps = 0;
	for (HWND w = GetWindow(g_hwnd, GW_HWNDPREV); w && steps < 400; w = GetWindow(w, GW_HWNDPREV), steps++)
	{
		if (!IsWindowVisible(w) || IsIconic(w)) continue;
		LONG_PTR ex = GetWindowLongPtrW(w, GWL_EXSTYLE);
		if (ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)) continue;   // overlays, tooltips: may be see-through
		BOOL cloaked = FALSE;
		if (SUCCEEDED(DwmGetWindowAttribute(w, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked) continue;
		RECT r;
		if (!GetWindowRect(w, &r)) continue;
		if (r.left <= me.left && r.top <= me.top && r.right >= me.right && r.bottom >= me.bottom)
		{
			covered = true;
			break;
		}
	}
	return covered;
}
bool OnScreen() { return g_hwnd && IsWindowVisible(g_hwnd) && !IsIconic(g_hwnd) && !Covered(); }
#endif

void ShowWindow()
{
	if (!g_hwnd) return;
	::ShowWindow(g_hwnd, SW_SHOW);
	if (IsIconic(g_hwnd)) ::ShowWindow(g_hwnd, SW_RESTORE);
	SetForegroundWindow(g_hwnd);
	if (g_shell) g_shell->OnWindowState();
	g_frames = std::max(g_frames, 2);
}

void ExitApp()
{
	if (dos_app_exit() != 0) g_quit = true;
}

void TrayNotice(const std::string& text)
{
	if (g_tray) g_tray->Notice(text);
}

void TrayInfo(const std::string& text)
{
	if (g_tray) g_tray->Info(text);
}

} // namespace app

#ifdef DOS_UI_SHOT
// ================================================================ test aid (not in the product exe)
// Built only with -DDOS_UI_SHOT: draws the shell into an offscreen WARP texture and writes it as a BMP, for
// looking at the UI where no display exists (wine without X). DOS_SHOT_OUT=file.bmp DOS_SHOT_W/H, DOS_SHOT_SCALE,
// DOS_SHOT_MOUSE=x,y (hover), DOS_SHOT_CLICK=x,y (a click before the shot).
static int EnvInt(const char* n, int def)
{
	const char* v = getenv(n);
	return v && *v ? atoi(v) : def;
}

// A tiny CPU rasterizer for ImGui's draw data (wine without a display has no Direct3D at all).
struct ShotTex {
	int w = 0, h = 0;
	std::vector<unsigned char> rgba;
};
static std::vector<ShotTex> g_shotTex(1);

static void ShotTextures(ImDrawData* dd)
{
	if (!dd->Textures) return;
	for (ImTextureData* t : *dd->Textures)
	{
		if (t->Status == ImTextureStatus_WantCreate || t->Status == ImTextureStatus_WantUpdates)
		{
			size_t id = t->TexID == ImTextureID_Invalid ? g_shotTex.size() : (size_t)t->TexID;
			if (id >= g_shotTex.size()) g_shotTex.resize(id + 1);
			ShotTex& st = g_shotTex[id];
			st.w = t->Width;
			st.h = t->Height;
			st.rgba.assign((size_t)st.w * st.h * 4, 0);
			const unsigned char* src = (const unsigned char*)t->GetPixels();
			for (int i = 0; i < st.w * st.h; i++)
			{
				if (t->Format == ImTextureFormat_RGBA32) memcpy(&st.rgba[(size_t)i * 4], src + i * 4, 4);
				else { st.rgba[(size_t)i * 4] = st.rgba[(size_t)i * 4 + 1] = st.rgba[(size_t)i * 4 + 2] = 255; st.rgba[(size_t)i * 4 + 3] = src[i]; }
			}
			t->SetTexID((ImTextureID)id);
			t->SetStatus(ImTextureStatus_OK);
		}
		else if (t->Status == ImTextureStatus_WantDestroy && t->UnusedFrames > 0)
		{
			t->SetTexID(ImTextureID_Invalid);
			t->SetStatus(ImTextureStatus_Destroyed);
		}
	}
}

static void ShotRaster(ImDrawData* dd, std::vector<float>& fb, int W, int H)
{
	for (int n = 0; n < dd->CmdListsCount; n++)
	{
		const ImDrawList* cl = dd->CmdLists[n];
		for (const ImDrawCmd& cmd : cl->CmdBuffer)
		{
			if (cmd.UserCallback) continue;
			size_t tid = (size_t)cmd.GetTexID();
			const ShotTex* tex = tid < g_shotTex.size() ? &g_shotTex[tid] : nullptr;
			int cx0 = std::max(0, (int)cmd.ClipRect.x), cy0 = std::max(0, (int)cmd.ClipRect.y);
			int cx1 = std::min(W, (int)std::ceil(cmd.ClipRect.z)), cy1 = std::min(H, (int)std::ceil(cmd.ClipRect.w));
			for (unsigned e = 0; e + 2 < cmd.ElemCount; e += 3)
			{
				const ImDrawVert* v[3];
				for (int k = 0; k < 3; k++) v[k] = &cl->VtxBuffer[cmd.VtxOffset + cl->IdxBuffer[cmd.IdxOffset + e + k]];
				float x0 = v[0]->pos.x, y0 = v[0]->pos.y, x1 = v[1]->pos.x, y1 = v[1]->pos.y, x2 = v[2]->pos.x, y2 = v[2]->pos.y;
				float area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
				if (std::fabs(area) < 1e-6f) continue;
				int bx0 = std::max(cx0, (int)std::floor(std::min({x0, x1, x2}))), bx1 = std::min(cx1, (int)std::ceil(std::max({x0, x1, x2})));
				int by0 = std::max(cy0, (int)std::floor(std::min({y0, y1, y2}))), by1 = std::min(cy1, (int)std::ceil(std::max({y0, y1, y2})));
				for (int y = by0; y < by1; y++)
					for (int x = bx0; x < bx1; x++)
					{
						float px = x + 0.5f, py = y + 0.5f;
						float w0 = ((x1 - px) * (y2 - py) - (x2 - px) * (y1 - py)) / area;
						float w1 = ((x2 - px) * (y0 - py) - (x0 - px) * (y2 - py)) / area;
						float w2 = 1 - w0 - w1;
						if (w0 < -1e-5f || w1 < -1e-5f || w2 < -1e-5f) continue;
						float c[4];
						for (int k = 0; k < 4; k++)
						{
							int sh = k * 8;
							c[k] = (w0 * ((v[0]->col >> sh) & 0xFF) + w1 * ((v[1]->col >> sh) & 0xFF) + w2 * ((v[2]->col >> sh) & 0xFF)) / 255.0f;
						}
						if (tex && tex->w > 0)
						{
							float u = w0 * v[0]->uv.x + w1 * v[1]->uv.x + w2 * v[2]->uv.x, vv = w0 * v[0]->uv.y + w1 * v[1]->uv.y + w2 * v[2]->uv.y;
							float fx = u * tex->w - 0.5f, fy = vv * tex->h - 0.5f;
							int ix = (int)std::floor(fx), iy = (int)std::floor(fy);
							float ax = fx - ix, ay = fy - iy;
							float t[4] = {0, 0, 0, 0};
							for (int q = 0; q < 4; q++)
							{
								int sx = std::clamp(ix + (q & 1), 0, tex->w - 1), sy = std::clamp(iy + (q >> 1), 0, tex->h - 1);
								float wq = ((q & 1) ? ax : 1 - ax) * ((q >> 1) ? ay : 1 - ay);
								const unsigned char* tp = &tex->rgba[((size_t)sy * tex->w + sx) * 4];
								for (int k = 0; k < 4; k++) t[k] += wq * tp[k] / 255.0f;
							}
							for (int k = 0; k < 4; k++) c[k] *= t[k];
						}
						float* d = &fb[((size_t)y * W + x) * 3];
						for (int k = 0; k < 3; k++) d[k] = c[k] * c[3] + d[k] * (1 - c[3]);
					}
			}
		}
	}
}

static int ShotMain()
{
	int w = EnvInt("DOS_SHOT_W", 1340), h = EnvInt("DOS_SHOT_H", 840);
	const char* scaleS = getenv("DOS_SHOT_SCALE");
	ui::SetDpi(scaleS && *scaleS ? (float)atof(scaleS) : 1.0f);
	w = (int)std::lround(w * ui::Dpi());
	h = (int)std::lround(h * ui::Dpi());
	int show = 1;
	dos_app_start("[]", &show);
	ImGui::CreateContext();
	ImGuiIO& io = ImGui::GetIO();
	io.DisplaySize = ImVec2((float)w, (float)h);
	io.BackendFlags |= ImGuiBackendFlags_RendererHasTextures | ImGuiBackendFlags_RendererHasVtxOffset;
	ui::ApplyTheme();
	g_shell = std::make_unique<Shell>(nullptr);
	SetTheShell(g_shell.get());
	if (const char* a = getenv("DOS_SHOT_SIMPLE")) g_shell->SetSimple(*a == '1', false);
	if (const char* pg = getenv("DOS_SHOT_PAGE")) g_shell->Show(atoi(pg));
	if (getenv("DOS_SHOT_AUTO")) { dos_auto_click(); }
	int mx = -1, my = -1, cx = -1, cy = -1;
	if (const char* m = getenv("DOS_SHOT_MOUSE")) sscanf(m, "%d,%d", &mx, &my);
	if (const char* c = getenv("DOS_SHOT_CLICK")) sscanf(c, "%d,%d", &cx, &cy);
	int c2x = -1, c2y = -1;   // DOS_SHOT_CLICK2: a second click after the first one was handled
	if (const char* c = getenv("DOS_SHOT_CLICK2")) sscanf(c, "%d,%d", &c2x, &c2y);
	std::vector<float> fb;
	// DOS_SHOT_FRAMES: more frames = more animation time (0.25 s each) before the shot (the Thread map's pulses).
	int frames = std::max(8, EnvInt("DOS_SHOT_FRAMES", 8));
	for (int f = 0; f < frames; f++)
	{
		io.DeltaTime = 0.25f;
		if (cx >= 0 && f == 1) { io.AddMousePosEvent((float)cx, (float)cy); io.AddMouseButtonEvent(0, true); }
		else if (cx >= 0 && f == 2) io.AddMouseButtonEvent(0, false);
		else if (c2x >= 0 && f == 4) { io.AddMousePosEvent((float)c2x, (float)c2y); io.AddMouseButtonEvent(0, true); }
		else if (c2x >= 0 && f == 5) io.AddMouseButtonEvent(0, false);
		else if (mx >= 0 && f >= 3) io.AddMousePosEvent((float)mx, (float)my);
		// DOS_SHOT_WHEEL=x,y,notches: the wheel is turned at that point from frame 7 on (to check that panels scroll)
		if (const char* w = getenv("DOS_SHOT_WHEEL"); w && f >= 7 && f < 10)
		{
			int wx = 0, wy = 0, wn = 0;
			if (sscanf(w, "%d,%d,%d", &wx, &wy, &wn) == 3) { io.AddMousePosEvent((float)wx, (float)wy); io.AddMouseWheelEvent(0, (float)wn); }
		}
		if (f == 3 || f == 6) g_shell->Refresh();
		// DOS_SHOT_SLEEP_MS: real time per frame, so jobs the page started (process list ...) can finish.
		if (int ms = EnvInt("DOS_SHOT_SLEEP_MS", 0); ms > 0) Sleep((DWORD)ms);
		g_shell->PollJobs();
		ImGui::NewFrame();
		g_shell->Draw();
		ImGui::Render();
		ShotTextures(ImGui::GetDrawData());
		fb.assign((size_t)w * h * 3, 0.0f);
		for (size_t i = 0; i < (size_t)w * h; i++) { fb[i * 3] = 6 / 255.0f; fb[i * 3 + 1] = 6 / 255.0f; fb[i * 3 + 2] = 8 / 255.0f; }
		if (f == frames - 1) ShotRaster(ImGui::GetDrawData(), fb, w, h);
	}
	if (const char* tr = getenv("DOS_SHOT_TRAY"))
	{
		// the tray window is drawn with GDI: its own picture, off and as during a game
		std::string base = tr;
		traypanel::RenderTo((base + "-off.bmp").c_str(), 1.0f, false);
		traypanel::RenderTo((base + "-on.bmp").c_str(), 1.0f, true);
	}
	const char* out = getenv("DOS_SHOT_OUT");
	FILE* fp = fopen(out && *out ? out : "shot.bmp", "wb");
	if (!fp) return 4;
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
	fwrite(&fh, sizeof fh, 1, fp);
	fwrite(&bh, sizeof bh, 1, fp);
	std::vector<unsigned char> row((size_t)w * 4);
	for (int y = 0; y < h; y++)
	{
		for (int x = 0; x < w; x++)
		{
			const float* p = &fb[((size_t)y * w + x) * 3];
			row[(size_t)x * 4] = (unsigned char)std::lround(std::clamp(p[2], 0.0f, 1.0f) * 255);
			row[(size_t)x * 4 + 1] = (unsigned char)std::lround(std::clamp(p[1], 0.0f, 1.0f) * 255);
			row[(size_t)x * 4 + 2] = (unsigned char)std::lround(std::clamp(p[0], 0.0f, 1.0f) * 255);
			row[(size_t)x * 4 + 3] = 255;
		}
		fwrite(row.data(), 1, row.size(), fp);
	}
	fclose(fp);
	return 0;
}
#endif

// ================================================================ entry point

void DockRetire();   // shell_dock.cpp (2.1.0-test70: the dock is taken off where an earlier version set it up)
bool WinRemapStillInEffect();   // winkey_remap.cpp
int WINAPI wWinMain(HINSTANCE inst, HINSTANCE, PWSTR, int)
{
	QueryPerformanceFrequency(&g_freq);
	QueryPerformanceCounter(&g_t0);
#ifdef DOS_UI_SHOT
	return ShotMain();
#endif
	SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);   // also in app.manifest
	int show = 1;
	g_openMsg = RegisterWindowMessageW(L"DomainOS.Toolbox.Open");
	int rc = dos_app_start(ArgsJson().c_str(), &show);
	g_locked = rc == -2;   // not Domain OS: the core started nothing
	if (rc >= 0)
	{
		// a second Toolbox started with --page dock: the running one opens the dock page (both elevated: allowed)
		if (rc == 0 && ArgPageDock()) if (HWND w = FindWindowW(L"DomainOSToolbox", nullptr)) PostMessageW(w, g_openMsg, 1, 0);
		return rc;
	}

	WNDCLASSEXW wc{};
	wc.cbSize = sizeof wc;
	wc.style = CS_HREDRAW | CS_VREDRAW;
	wc.lpfnWndProc = WndProc;
	wc.hInstance = inst;
	wc.hIcon = LoadIconW(inst, MAKEINTRESOURCEW(1));
	wc.hIconSm = (HICON)LoadImageW(inst, MAKEINTRESOURCEW(1), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0);
	wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
	wc.lpszClassName = L"DomainOSToolbox";
	RegisterClassExW(&wc);
	// Hidden at first; 1340 x 840 DIP (the advanced size; SetSimple sets the simple one).
	g_hwnd = CreateWindowExW(0, wc.lpszClassName, L"Domain OS", WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, 1340, 840, nullptr, nullptr, inst, nullptr);
	if (!g_hwnd) return 1;
	ui::SetDpi(WindowScale(g_hwnd));
	SetWindowPos(g_hwnd, nullptr, 0, 0, (int)std::lround(1340 * ui::Dpi()), (int)std::lround(840 * ui::Dpi()), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
	if (!CreateDevice())
	{
		Cleanup();
		MessageBoxW(nullptr, L"Direct3D 11 is not available.", L"Domain OS Toolbox", MB_OK | MB_ICONERROR);
		return 1;
	}
	if (!g_warp) core::Log("UI: software rendering (WARP) is not available, the graphics card draws the window", core::Sev::Warn);

	IMGUI_CHECKVERSION();
	ImGui::CreateContext();
	ImGui_ImplWin32_Init(g_hwnd);
	ImGui_ImplDX11_Init(g_dev, g_ctx);
	ui::ApplyTheme();

	if (g_locked)
	{
		// the lock screen: no shell, tray, dock update or error popup; a smaller centred window
		chrome::Dwm(g_hwnd);
		int lw = (int)std::lround(900 * ui::Dpi()), lh = (int)std::lround(560 * ui::Dpi());
		RECT wa{};
		SystemParametersInfoW(SPI_GETWORKAREA, 0, &wa, 0);
		SetWindowPos(g_hwnd, nullptr, wa.left + (wa.right - wa.left - lw) / 2, wa.top + (wa.bottom - wa.top - lh) / 2, lw, lh, SWP_NOZORDER | SWP_NOACTIVATE);
		::ShowWindow(g_hwnd, SW_SHOW);
		SetForegroundWindow(g_hwnd);
		g_frames = 2;
		MSG m;
		double lastFrame = -1;
		while (!g_quit)
		{
			DWORD timeout = g_frames > 0 ? 16 : INFINITE;
			if (g_wakeAt > 0) timeout = std::min<DWORD>(timeout, (DWORD)std::max(0.0, std::ceil((g_wakeAt - app::Now()) * 1000.0)));
			MsgWaitForMultipleObjectsEx(0, nullptr, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
			while (PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE))
			{
				if (m.message == WM_QUIT) g_quit = true;
				if (IsInput(m.message)) g_frames = std::max(g_frames, 3);
				TranslateMessage(&m);
				DispatchMessageW(&m);
			}
			if (g_wakeAt > 0 && app::Now() >= g_wakeAt) { g_wakeAt = 0; g_frames = std::max(g_frames, 2); }
			if (g_frames > 0 && app::OnScreen() && app::Now() - lastFrame >= 1.0 / 60.0 - 0.0005)
			{
				Render();
				lastFrame = app::Now();
				g_frames--;
			}
		}
		ImGui_ImplDX11_Shutdown();
		ImGui_ImplWin32_Shutdown();
		ImGui::DestroyContext();
		Cleanup();
		if (g_hwnd) DestroyWindow(g_hwnd);
		return 0;
	}
	g_shell = std::make_unique<Shell>(g_hwnd);
	SetTheShell(g_shell.get());
	g_shell->OnCreated();
	ChangeWindowMessageFilterEx(g_hwnd, g_openMsg, MSGFLT_ALLOW, nullptr);
	ChangeWindowMessageFilterEx(g_hwnd, WM_CLOSE, MSGFLT_ALLOW, nullptr);
	ChangeWindowMessageFilterEx(g_hwnd, WM_SYSCOMMAND, MSGFLT_ALLOW, nullptr);
	// 2.1.0-test70: no Domain Dock, so no tray relay for it (tray_relay.cpp stays in the sources)
	// The dock's tray runs: elevated programs (GearUP) re-add their icons to it. 2.1.0-test41 (owner: "GearUP is gone
	// from the tray again" after a restart): the dock's tray may come up after Toolbox, and its own request is lost when
	// Toolbox is not running yet; so Toolbox looks every 3 s for the first 5 minutes (then every 30 s) and asks again
	// whenever the dock's tray window is new.
	// The Windows key relay (F24 back into the Windows key) only while the key remapping of the dock era is still in
	// effect: it is put back by DockRetire, and Windows reads it at start-up, so until the next restart the keys need it.
	if (WinRemapStillInEffect()) StartWinKeyRelay();
	SetTimer(g_hwnd, kTrayHostTimer, 3000, nullptr);
	CheckTrayHost();
	if (ArgPageDock()) { g_shell->OpenDockPage(); show = 1; }
	g_errors = std::make_unique<ErrorPopup>(
		[] { return core::TakeJson(dos_shell_state())["game_running"].Bool(); },
		[] { return g_hwnd; },
		[](const std::string& t) { app::TrayNotice(t); });
	g_tray = std::make_unique<Tray>(g_hwnd, [] { app::ShowWindow(); }, [] { app::ExitApp(); });
	DockRetire();   // 2.1.0-test70: Domain Dock is out of Toolbox; a dock set up earlier is taken off once (shell_dock.cpp)
	g_shell->RestoreGeometry();
	if (show) app::ShowWindow();
	else g_shell->OnWindowState();

	HANDLE handles[2];
	DWORD n = 0;
	HANDLE showEv = (HANDLE)dos_show_event();
	HANDLE stateEv = (HANDLE)dos_state_event();
	DWORD showIdx = (DWORD)-1, stateIdx = (DWORD)-1;
	if (showEv) { showIdx = n; handles[n++] = showEv; }
	if (stateEv) { stateIdx = n; handles[n++] = stateEv; }
	uint64_t version = dos_state_version();
	g_frames = 2;
	double lastFrame = -1;
	bool lastSeen = app::OnScreen();
	while (!g_quit)
	{
		DWORD timeout = INFINITE;
		double now = app::Now();
		if (g_wakeAt > 0) timeout = (DWORD)std::max(0.0, std::ceil((g_wakeAt - now) * 1000.0));
		if (!stateEv) timeout = std::min<DWORD>(timeout, 250);   // no event from the core: poll the version
		// 1.17.5: at most 60 frames a second. Present(1) waits for the monitor, and on a 240 Hz monitor a mouse moving
		// over the window drew 240 software frames a second on every core.
		bool seen = app::OnScreen();
		if (seen != lastSeen)
		{
			lastSeen = seen;
			if (g_shell) g_shell->OnWindowState();   // the core hears it too: its window-only work stops
			if (seen) g_frames = std::max(g_frames, 2);
		}
		if (g_frames > 0 && seen) timeout = (DWORD)std::max(0.0, std::ceil((lastFrame + 1.0 / 60.0 - now) * 1000.0));
		else if (!seen && IsWindowVisible(g_hwnd) && !IsIconic(g_hwnd)) timeout = std::min<DWORD>(timeout, 500);   // covered: look again twice a second
		DWORD w = MsgWaitForMultipleObjectsEx(n, handles, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
		if (showIdx != (DWORD)-1 && w == WAIT_OBJECT_0 + showIdx) app::ShowWindow();
		MSG m;
		while (PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE))
		{
			if (m.message == WM_QUIT) g_quit = true;
			if (IsInput(m.message)) g_frames = std::max(g_frames, 3);
			TranslateMessage(&m);
			DispatchMessageW(&m);
		}
		if (g_quit) break;
		uint64_t v = dos_state_version();
		if (v != version)
		{
			version = v;
			OnCore();
			g_frames = std::max(g_frames, 2);
		}
		g_shell->PollJobs();
		now = app::Now();
		g_errors->Poll(now);
		if (g_wakeAt > 0 && now >= g_wakeAt)
		{
			g_wakeAt = 0;
			g_frames = std::max(g_frames, 2);
		}
		if (g_frames > 0)
		{
			if (app::OnScreen())
			{
				if (now - lastFrame >= 1.0 / 60.0 - 0.0005)
				{
					Render();
					lastFrame = app::Now();
					g_frames--;
				}
			}
			else
				g_frames = 0;
		}
	}
	(void)stateIdx;
	if (g_shell) g_shell->SaveGeometry();   // App.CleanUp: _window?.SaveGeometry() on every way out
	g_tray.reset();
	g_errors.reset();
	SetTheShell(nullptr);
	g_shell.reset();
	ImGui_ImplDX11_Shutdown();
	ImGui_ImplWin32_Shutdown();
	ImGui::DestroyContext();
	Cleanup();
	if (g_hwnd) DestroyWindow(g_hwnd);
	return 0;
}
