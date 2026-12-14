#include "lab_smoke.h"

#ifdef DOS_UI_SHOT
#include <windows.h>
#include <malloc.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <mutex>
#include <set>
#include <string>
#include <unordered_map>
#include <vector>

#include "imgui_internal.h"
#include "shell.h"
#include "ui.h"

// ---- freed memory stays unusable for a while and is filled with 0xDD: a read through an old reference then finds
// nonsense every time, not only when the block happened to be used again (json.h checks for it)
namespace {
std::mutex g_heapGate;
std::deque<void*>* g_dead = nullptr;
thread_local bool g_inHeap = false;
}
void* operator new(size_t n)
{
	if (void* p = malloc(n ? n : 1)) return p;
	abort();
}
void operator delete(void* p) noexcept
{
	if (!p) return;
	if (g_inHeap)
	{
		free(p);
		return;
	}
	g_inHeap = true;
	memset(p, 0xDD, _msize(p));
	{
		std::lock_guard<std::mutex> l(g_heapGate);
		if (!g_dead) g_dead = new std::deque<void*>();
		g_dead->push_back(p);
		if (g_dead->size() > 60000)
		{
			free(g_dead->front());
			g_dead->pop_front();
		}
	}
	g_inHeap = false;
}
void operator delete(void* p, size_t) noexcept { operator delete(p); }

// ---- what is drawn
namespace {
std::unordered_map<ImGuiID, ImRect> g_items;   // of the last frame: the part that can be clicked
std::unordered_map<ImGuiID, std::string> g_names;

// Never clicked: they leave the PC (links, Explorer, the file dialog, updates, the tester key), end the program or
// delete files. Names after "##" of ui::Button, or the ids of the small hit areas.
const char* kNever[] = {"factory", "openlog", "jopen", "trimp", "nvimp", "nv", "maker", "pbsite", "pbdl", "pbshow", "install", "rollback", "channel", "chknow", "savekey", "rmkey",
                        "clean", "cleanbin", "##cap_min", "##cap_max", "##cap_close"};
bool Never(ImGuiID id)
{
	auto it = g_names.find(id);
	if (it == g_names.end()) return false;
	const std::string& n = it->second;
	size_t h = n.find("##");
	for (const char* x : kNever)
		if (n == x || (h != std::string::npos && n.substr(h + 2) == x)) return true;
	return false;
}
std::string NameOf(ImGuiID id)
{
	auto it = g_names.find(id);
	char b[16];
	snprintf(b, sizeof b, "%08X", id);
	return it == g_names.end() ? b : it->second;
}
} // namespace

void ImGuiTestEngineHook_ItemAdd(ImGuiContext* ctx, ImGuiID id, const ImRect& bb, const ImGuiLastItemData*)
{
	if (id == 0 || ctx->CurrentWindow == nullptr || ctx->CurrentWindow->SkipItems) return;
	ImRect r = bb;
	r.ClipWith(ctx->CurrentWindow->ClipRect);
	if (r.GetWidth() > 2 && r.GetHeight() > 2) g_items[id] = r;
}
void ImGuiTestEngineHook_ItemInfo(ImGuiContext*, ImGuiID, const char*, ImGuiItemStatusFlags) {}
void ImGuiTestEngineHook_Log(ImGuiContext*, const char*, ...) {}
const char* ImGuiTestEngine_FindItemDebugLabel(ImGuiContext*, ImGuiID) { return nullptr; }

void lab::Named(ImGuiID id, std::string_view name) { g_names[id] = std::string(name); }

int lab::Smoke(Shell& shell, void (*frame)())
{
	ImGui::GetCurrentContext()->TestEngineHookItems = true;
	ImGuiIO& io = ImGui::GetIO();
	auto draw = [&](int n, int ms = 0) {
		for (int i = 0; i < n; i++)
		{
			g_items.clear();
			if (ms) Sleep((DWORD)ms);
			frame();
		}
	};
	auto press = [&](ImVec2 at) {
		io.AddMousePosEvent(at.x, at.y);
		draw(2);
		io.AddMouseButtonEvent(0, true);
		draw(1);
		io.AddMouseButtonEvent(0, false);
		draw(2);
	};
	auto click = [&](ImGuiID id) {
		auto it = g_items.find(id);
		if (it == g_items.end()) return false;
		ImVec2 at = it->second.GetCenter();
		press(at);
		if (ui::Confirming(id).armed || ui::ConfirmPending())
		{
			Sleep(550);
			press(at);
		}
		if (io.WantTextInput)
		{
			io.AddInputCharactersUTF8("smoke.exe");
			draw(2);
		}
		draw(2, 15);   // the answer of a quick job
		return true;
	};
	struct Way {
		int tool;                    // 0 = the parameters
		std::vector<ImGuiID> path;   // the clicks that lead to the control, itself last
	};
	std::deque<Way> todo;
	std::set<ImGuiID> known;
	int clicks = 0;
	ImGuiID settings = 0;
	auto open = [&](int tool) {
		io.AddKeyEvent(ImGuiKey_Escape, true);
		draw(1);
		io.AddKeyEvent(ImGuiKey_Escape, false);
		draw(1);
		if (tool) shell.OpenTool(tool);
		else click(settings);
		draw(4);
	};
	auto add = [&](const Way& from) {
		for (const auto& [id, r] : g_items)
		{
			if (!known.insert(id).second) continue;
			if (NameOf(id) == "##settings") settings = id;
			Way w = from;
			w.path.push_back(id);
			if (w.path.size() <= 4 && !Never(id)) todo.push_back(w);
		}
	};
	draw(3);
	for (auto& [id, r] : g_items)
		if (NameOf(id) == "##settings") settings = id;
	std::vector<int> tools = Shell::ToolIds();
	tools.push_back(0);
	for (int t : tools)
	{
		printf("smoke: tool %d\n", t);
		fflush(stdout);
		open(t);
		draw(12, 60);   // lists that a job fills
		add({t, {}});
		while (!todo.empty())
		{
			Way w = todo.front();
			todo.pop_front();
			open(w.tool);
			bool there = true;
			for (size_t i = 0; i < w.path.size() && there; i++)
			{
				if (i + 1 == w.path.size())
				{
					printf("smoke:   %d %s\n", w.tool, NameOf(w.path[i]).c_str());
					fflush(stdout);
				}
				there = click(w.path[i]);
			}
			if (!there) continue;
			clicks++;
			std::string n = NameOf(w.path.back());
			if (n != "##row" && n != "##cat" && n != "##view" && n != "##pal" && n != "##settings" && n != "Open the thread rules##gorules") add(w);   // these lead to other tools, which have their own turn
		}
	}
	printf("smoke: ok, %d controls clicked\n", clicks);
	fflush(stdout);
	return 0;
}
#endif
