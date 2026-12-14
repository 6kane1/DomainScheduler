// The lab build only (DOS_UI_SHOT, lab/winelab.sh): opens every tool and clicks every control that is drawn.
#pragma once
#ifdef DOS_UI_SHOT
#include <string_view>

#include "imgui.h"
class Shell;
namespace lab {
/// The name of a control, for the log and the list of what is never clicked.
void Named(ImGuiID id, std::string_view name);
/// Returns the exit code; `frame` draws one frame of the window.
int Smoke(Shell& shell, void (*frame)());
}
#define LAB_NAMED(ID, NAME) lab::Named(ID, NAME)
#else
#define LAB_NAMED(ID, NAME) ((void)0)
#endif
