#include "im_error.h"

#include <windows.h>

#include <cstdio>
#include <set>
#include <string>

#include "core.h"
#include "imgui.h"
#include "imgui_internal.h"

static void Report(const std::string& what)
{
#ifdef DOS_UI_SHOT
	fprintf(stderr, "UI ERROR: %s\n", what.c_str());
	fflush(stderr);
	TerminateProcess(GetCurrentProcess(), 3);
#else
	static std::set<std::string> told;   // a slip repeats in every frame: one line each
	if (told.insert(what).second) core::Log("UI: " + what, core::Sev::Warn);
#endif
}

void DosImAssert(const char* expr, const char* file, int line)
{
	std::string f = file;
	size_t slash = f.find_last_of("/\\");
	Report(std::string(expr) + " (" + (slash == std::string::npos ? f : f.substr(slash + 1)) + ":" + std::to_string(line) + ")");
}

void imerror::Install()
{
	ImGuiIO& io = ImGui::GetIO();
	io.ConfigErrorRecoveryEnableAssert = false;
	io.ConfigErrorRecoveryEnableTooltip = false;
	ImGui::GetCurrentContext()->ErrorCallback = [](ImGuiContext*, void*, const char* msg) { Report(msg); };
}
