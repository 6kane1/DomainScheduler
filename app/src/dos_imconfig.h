// ImGui's compile-time options (build.sh: IMGUI_USER_CONFIG). An IM_ASSERT that fails is a layout slip or a lost graphics
// device. With the default assert() it ended the whole program, while a game had changed values; the product writes it to
// the journal once and goes on, as ImGui does itself with NDEBUG. The lab build (DOS_UI_SHOT) ends at once, so the lab
// sees it.
#pragma once
void DosImAssert(const char* expr, const char* file, int line);
#define IM_ASSERT(_EXPR) ((_EXPR) ? (void)0 : DosImAssert(#_EXPR, __FILE__, __LINE__))
#define IMGUI_DISABLE_DEBUG_TOOLS
#define IMGUI_DISABLE_DEMO_WINDOWS
#ifdef DOS_UI_SHOT
#define IMGUI_ENABLE_TEST_ENGINE   // lab_smoke.cpp hears of every control that is drawn
#endif
