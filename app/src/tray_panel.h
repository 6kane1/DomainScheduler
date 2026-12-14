// The tray window (1.17.6-test9): a small panel in the look of the tools view, shown by a click on the tray icon.
// The session facts, the two optimizers with their switches, and Open / Put all back / Exit. It closes when it
// loses the focus or on Esc. Drawn with GDI in its own popup window (the main window may be hidden).
#pragma once
#include <windows.h>

#include <functional>

namespace traypanel {
/// Shows the panel near `at` (the cursor at the tray icon); a second call while it is open closes it.
void Show(HWND owner, POINT at, std::function<void()> open, std::function<void()> exit);
/// Closes the panel when it is open.
void Hide();
#ifdef DOS_UI_SHOT
/// Screenshots only: draws the panel into a 24-bit BMP file; `working` shows it as during a game.
bool RenderTo(const char* path, float scale, bool working);
#endif
}
