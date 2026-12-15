// The tools view (the owner's reference v6, 02.12.2026): the index of sections at the left, the numbered list of
// tools in the middle, the detail panel of the selected tool at the right, a status line at the bottom. A tool
// that still has its own page opens it in the middle. Owner: app shell.
#include <windows.h>
#include <shobjidl.h>

#include <algorithm>
#include <cmath>
#include <deque>
#include <map>
#include <string>
#include <vector>

#include "chrome.h"
#include "core.h"
#include "core_bridge.h"
#include "dos_core.h"
#include "lab_smoke.h"
#include "page.h"
#include "pages/pages_b.h"
#include "shell.h"
#include "ui.h"
#include "widgets.h"

namespace {

enum class Kind { Game, Sys, Profile, Rules, Page, Topo, Clean, Rollback, Mask, Aff, Programs, Reserve, Irq, Startup, Snapshots, Journal, NvDriver };

struct Tool {
	int id;
	const char* cat;      // OPT, CPU, SYS, LOG
	Kind kind;
	const char* name;     // English keys of L::T
	const char* desc;
	PageId page;          // Kind::Page: the page shown in the middle
	const char* scope;
	const char* key = "";   // Kind::Clean: the kind of files (system/cleanup.rs)
};

const Tool kTools[] = {
	{1, "OPT", Kind::Game, "Game threads", "Thread priorities by the game's profile", PageId::Count, "While a game runs"},
	// 2 "System threads" (lowering background threads while a game runs) was removed by the owner on 2026-12-09.
	{3, "OPT", Kind::Profile, "Game profile", "The process part of the game's profile", PageId::Count, "While a game runs"},
	{4, "OPT", Kind::Rules, "Thread rules", "The first rule that fits wins, top-down", PageId::Count, "While a game runs"},
	{5, "CPU", Kind::Mask, "Game mask", "Cores Windows prefers for the game", PageId::Count, "While a game runs"},
	{6, "CPU", Kind::Aff, "Process affinity", "Cores the game cannot leave", PageId::Count, "While a game runs"},
	{7, "CPU", Kind::Programs, "Programs", "Own cores for single programs", PageId::Count, "While a game runs"},
	{8, "CPU", Kind::Irq, "Interrupts", "Which core a device is served on", PageId::Count, "By a button"},
	{9, "CPU", Kind::Reserve, "Core reserve", "Windows keeps programs off the reserved cores", PageId::Count, "After a restart"},
	{10, "CPU", Kind::Topo, "CPU topology", "Cores, threads and caches of this processor", PageId::Count, "Display only"},
	{11, "CLN", Kind::Clean, "Update cache", "Packages that are already installed", PageId::Count, "By a button", "updates"},
	{12, "CLN", Kind::Clean, "Temporary files", "Temp of the user and of Windows", PageId::Count, "By a button", "temp"},
	{13, "CLN", Kind::Clean, "Error reports", "Reports and dumps older than 7 days", PageId::Count, "By a button", "reports"},
	{14, "CLN", Kind::Clean, "Program caches", "Discord, Steam, browsers", PageId::Count, "By a button", "apps"},
	{15, "CLN", Kind::Clean, "Shader caches", "Built again at the first start of a game", PageId::Count, "By a button", "shaders"},
	{16, "CLN", Kind::Clean, "Recycle bin", "Every drive", PageId::Count, "By a button", "bin"},
	{17, "SYS", Kind::Page, "Power plan", "The Windows power scheme", PageId::Power, "Always"},
	{18, "GPU", Kind::Page, "Graphics card", "Overclock: clocks of the core and the memory, profiles", PageId::Gpu, "Always"},
	{24, "GPU", Kind::NvDriver, "NVIDIA driver", "3D settings of the driver by sections, like Profile Inspector", PageId::NvDriver, "Always"},
	{19, "SYS", Kind::Page, "System changes", "Windows settings, each with a way back", PageId::Changes, "Always"},
	{20, "SYS", Kind::Startup, "Autostart", "Programs Windows starts at logon", PageId::Count, "By a button"},
	{21, "PRF", Kind::Snapshots, "Profiles", "Snapshots of the Toolbox settings, to a file and back", PageId::Count, "By a button"},
	{22, "LOG", Kind::Journal, "Action journal", "What the program did, line by line", PageId::Count, "Display only"},
	{23, "LOG", Kind::Rollback, "Put everything back", "Returns what the program changed", PageId::Count, "By a button"},
};
const int kToolCount = (int)(sizeof kTools / sizeof kTools[0]);

const char* kCats[][2] = {{"ALL", "All"}, {"OPT", "Optimization"}, {"CPU", "Cores"}, {"GPU", "Graphics"}, {"CLN", "Cleanup"}, {"SYS", "System"}, {"PRF", "Profiles"}, {"LOG", "Journal"}};
const int kCatCount = (int)(sizeof kCats / sizeof kCats[0]);

std::string CatName(const char* cat)
{
	for (auto& c : kCats)
		if (std::string(c[0]) == cat) return L::T(c[1]);
	return cat;
}

const Tool* Find(int id)
{
	for (const Tool& t : kTools)
		if (t.id == id) return &t;
	return nullptr;
}

std::string Pad(int n)
{
	char b[8];
	snprintf(b, sizeof b, "%02d", n);
	return b;
}

struct Rule {
	std::string title, shown, match, matchLabel, pattern, prio, prioLabel, boost, ideal, tid;
	bool enabled = true;
	int hits = -1;
	int refused = 0;   // matching threads that did not get the priority
};

std::vector<ui::Opt> Opts(const json::Value& a)
{
	std::vector<ui::Opt> o;
	for (const json::Value& v : a.Arr()) o.emplace_back(v["key"].Str(), v["label"].Str());
	return o;
}

std::string Q(const std::string& s) { return json::Quote(s); }

/// A click area without drawing; true on a click. The cursor is left where the caller put it.
bool Hit(const char* id, ImRect r, bool* hovered = nullptr)
{
	ImVec2 save = ImGui::GetCursorScreenPos();
	ImGui::SetCursorScreenPos(r.Min);
	LAB_NAMED(ImGui::GetID(id), id);
	bool c = ImGui::InvisibleButton(id, ImVec2(std::max(1.0f, r.GetWidth()), std::max(1.0f, r.GetHeight())));
	bool h = ImGui::IsItemHovered();
	if (h) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
	if (hovered) *hovered = h;
	ImGui::SetCursorScreenPos(save);
	return c;
}

void Star(ImDrawList* dl, ImVec2 c, float r, bool on, ImU32 col)
{
	ImVec2 p[10];
	for (int i = 0; i < 10; i++)
	{
		float a = -1.5707963f + (float)i * 0.6283185f;
		float rr = (i % 2) ? r * 0.45f : r;
		p[i] = ImVec2(c.x + std::cos(a) * rr, c.y + std::sin(a) * rr);
	}
	if (on)
	{
		for (int i = 0; i < 10; i++)
		{
			ImVec2 tri[3] = {c, p[i], p[(i + 1) % 10]};
			dl->AddConvexPolyFilled(tri, 3, col);
		}
	}
	dl->AddPolyline(p, 10, col, ImDrawFlags_Closed, ui::S(1.3f));
}

/// The reference's switch: 34 x 20, off = a grey knob in a dark box, on = white with a dark knob.
bool Switch(const char* id, bool on, bool enabled = true)
{
	ImRect r = ui::Place(ImVec2(std::round(ui::S(34)), std::round(ui::S(20))));
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float op = enabled ? 1.0f : 0.4f;
	ui::DrawBorder(dl, r, ui::C(on ? "Strong" : "Pop", op), ui::C(on ? "Strong" : "Edge", op), 1, ui::RadiusSm);
	float k = std::round(ui::S(14));
	float x = on ? r.Max.x - ui::S(3) - k : r.Min.x + ui::S(3);
	float y = std::round(r.GetCenter().y - k / 2);
	dl->AddRectFilled(ImVec2(std::round(x), y), ImVec2(std::round(x) + k, y + k), ui::C(on ? "Ink" : "Dim", op), ui::S(2));
	return enabled && Hit(id, r);
}

struct ToolsState {
	int view = 0;                 // 0 tools, 1 favorites, 2 recent
	std::string cat = "ALL";
	int sel = 0;                  // the selected tool, 0 = none
	int page = -1;                // a tool's own page shown in the middle (index of pages_), -1 = the list
	int pageTool = 0;
	std::vector<int> fav, recent;
	bool loaded = false;
	// optimization data (ffi/pages/opt.rs)
	json::Kept d;
	std::string game, sig, err;
	std::vector<Rule> rules;
	ui::Combo cGame, cCls, cIo, cMem, cEco, cBoost;
	std::vector<ui::Combo> cPrio;
	int edit = -2;                // -2 none, -1 new, >= 0 a rule
	std::string eTitle, ePattern;
	ui::Combo eMatch, ePrio, eBoost, eIdeal, eWhich;
	bool confirmSys = false, addOpen = false;
	std::string addName, addErr;
	bool clicked = false, clickedWas = false;   // Game threads was switched, the answer is not here yet
	double clickedAt = 0;
	// what the list shows beside the tools (other.rs tool_states), and the optimization data: read off this thread
	json::Kept states;
	pagesb::Job statesJob, optJob, updJob, gpuTempJob, gpuLiveJob;
	uint64_t statesEdits = 0, optEdits = 0;
	double statesAt = -100;
	// search
	// cleanup: what each kind would free (bytes, -1 = not counted yet), where it lies, the running jobs
	std::vector<std::pair<std::string, double>> cleanBytes;
	std::vector<std::pair<std::string, std::string>> cleanWhere;
	pagesb::Job scanJob, cleanJob;
	bool scanned = false;
	std::string cleanNote, cleanKey;
	// the two core tools: [0] the game mask (processor sets), [1] the process affinity
	struct CoreDraft {
		bool loaded = false, on = false;
		uint64_t mask = 0, applied = 0;
		ui::Combo basis;
		std::string err;
	} core[2];
	json::Kept coresJ, topoJ;
	// the overclock window (three columns: profiles, offsets, the card now)
	json::Kept gpuJ;
	bool gpuAsked = false, gpuRename = false;
	pagesb::Job gpuJob;
	std::string gpuName, gpuNewName, gpuTemp;
	double gpuTempAt = -10;
	// 2.1.1-test2, the undervolt mode: the limit field (dirty = typed, not sent yet), the live readout, its change counter
	std::string gpuUvLimit;
	bool gpuUvDirty = false;
	// 2.1.1-test4: the switch was clicked with an empty limit: the field gets the focus once, a red line asks for it
	bool gpuUvNeedLimit = false, gpuUvFocus = false;
	json::Kept gpuLive;
	int64_t gpuRev = -1;
	// the settings block (one block in the middle: program, updates, reset)
	bool setLoaded = false, autoOn = false, autoReady = false, checkUpd = true;
	json::Kept setJ, updJ;
	double updAt = -10;
	ui::Combo cLang;
	pagesb::Job autoRead, autoSet, keySave;
	std::string keyTyped, keyState;
	// 2.1.1-test5, the settings file: the import preview (null = none), a tick per section, the note under the buttons
	json::Kept trJ;
	std::deque<bool> trTick;
	std::string trNote;
	bool trErr = false;
	std::string resetErr;               // the factory reset was refused
	std::vector<std::string> trLater;   // Undo import asks: these were changed after the import
	// the Interrupts tool: the devices, the choice per device, the 5 second check, the jobs
	json::Kept irqJ;
	bool irqAsked = false;
	pagesb::Job irqList, irqCheck, irqWrite;
	std::vector<ui::Combo> irqSel;
	std::vector<std::string> irqRes;
	int irqChecking = -1;
	std::string irqNote;
	// the Action journal tool
	json::Kept jourJ;
	double jourAt = -10;
	// the Profiles tool
	json::Kept snapJ;
	bool snapLoaded = false;
	std::string snapName, snapNote;
	bool snapErr = false;
	// the installed games (Game profile) and the mode of System threads
	json::Kept findJ;
	bool findAsked = false;
	pagesb::Job findJob;
	std::string findErr;
	ui::Combo cWhen;
	bool whenLoaded = false, confirmAlways = false, confirmEac = false, confirmVg = false;
	// the Autostart tool
	json::Kept startJ;
	bool startLoaded = false;
	std::string startErr;
	// the Core reserve tool
	json::Kept resJ;
	bool resLoaded = false;
	pagesb::Job resJob;
	std::string resNote;
	// the Programs tool: the list, the editor (-2 closed, -1 a new program, >= 0 a row)
	json::Kept progJ;
	bool progLoaded = false;
	int progEdit = -2;
	std::string progName, progErr;
	uint64_t progMask = 0;
	// the NVIDIA driver tool (gpu/nv_drs.rs): the profile's settings, one combo per catalog setting, the jobs
	json::Kept nvJ, nvPrevJ;
	bool nvAsked = false;
	pagesb::Job nvJob, nvAct, nvPrev;
	std::string nvTarget = "base", nvSec = "frames", nvQuery, nvNote, nvFile;
	bool nvNoteErr = false;
	int nvLevel = 1;              // 0 basic, 1 + advanced, 2 + service
	int nvOverlay = 0;            // 0 none, 1 confirm Apply, 2 the .nip files, 3 the import preview
	std::vector<ui::Combo> nvCombo;
	std::vector<std::string> nvOrig;
	ui::Combo nvFor;
	bool palette = false;
	std::string query;
	int hit = 0;                  // the row of the search the arrows are on
	double lastTick = -1;
};

std::vector<int> ParseIds(const std::string& s)
{
	std::vector<int> v;
	int n = 0;
	bool any = false;
	for (char c : s)
	{
		if (c >= '0' && c <= '9') { n = n * 10 + (c - '0'); any = true; }
		else { if (any && Find(n)) v.push_back(n); n = 0; any = false; }
	}
	if (any && Find(n)) v.push_back(n);
	return v;
}

std::string JoinIds(const std::vector<int>& v)
{
	std::string s;
	for (int i : v) s += (s.empty() ? "" : ",") + std::to_string(i);
	return s;
}

bool Has(const std::vector<int>& v, int id) { return std::find(v.begin(), v.end(), id) != v.end(); }

} // namespace

// ================================================================ state

static ToolsState& TS(void*& slot)
{
	if (slot == nullptr) slot = new ToolsState();
	return *(ToolsState*)slot;
}

static void SetOpt(ToolsState& s, json::Value data, bool force)
{
	if (s.d["game_on"].Bool() != data["game_on"].Bool()) s.statesAt = -100;   // the core tools wait or work now
	s.d = std::move(data);
	s.game = s.d["selected"].Str();
	const json::Value& p = s.d["profile"];
	std::string sig = s.game + "|" + L::Lang() + "|" + p["class"].Str() + p["io"].Str() + p["mem"].Str() + p["eco"].Str() + "/" + p["boost"].Str() + "|" + std::to_string(s.d["games"].Arr().size());
	std::vector<Rule> rules;
	for (const json::Value& r : p["rules"].Arr())
	{
		Rule x;
		x.title = r["title"].Str();
		x.shown = r["shown"].Str();
		x.match = r["match"].Str();
		x.matchLabel = r["match_label"].Str();
		x.pattern = r["pattern"].Str();
		x.prio = r["prio"].Str();
		x.prioLabel = r["prio_label"].Str();
		x.boost = r["boost"].Str();
		x.ideal = r["ideal"].Str();
		x.tid = r["tid"].Str();
		x.enabled = r["enabled"].Bool(true);
		x.hits = r["hits"].Int(-1);
		x.refused = r["refused"].Int(0);
		sig += "|" + x.title + x.match + x.pattern + x.prio + x.boost + x.ideal + x.tid + (x.enabled ? "1" : "0");
		rules.push_back(std::move(x));
	}
	s.rules = std::move(rules);
	if (s.clicked && s.d["game_on"].Bool() != s.clickedWas) s.clicked = false;
	if (!force && sig == s.sig) return;
	s.sig = sig;
	const json::Value& o = s.d["options"];
	std::vector<ui::Opt> games;
	for (const json::Value& g : s.d["games"].Arr()) games.emplace_back(g["exe"].Str(), g["exe"].Str());
	auto mk = [](std::vector<ui::Opt> items, const std::string& key, float w) {
		ui::Combo c(w, std::move(items));
		c.height = 26;
		c.margin = ui::Thick(0);
		c.Select(key);
		return c;
	};
	s.cGame = mk(games, s.game, 150);
	s.cCls = mk(Opts(o["class"]), p["class"].Str(), 150);
	s.cIo = mk(Opts(o["io"]), p["io"].Str(), 150);
	s.cMem = mk(Opts(o["mem"]), p["mem"].Str(), 150);
	s.cEco = mk(Opts(o["eco"]), p["eco"].Str(), 150);
	s.cBoost = mk(Opts(o["boost"]), p["boost"].Str(), 150);
	s.cPrio.clear();
	for (const Rule& r : s.rules) s.cPrio.push_back(mk(Opts(o["prio"]), r.prio, 112));
}

static void LoadOpt(ToolsState& s, bool force) { SetOpt(s, bridge::Opt(s.game), force); }

/// Everything read from the settings is read again: a profile or a settings file replaced them, and a draft left here
/// (the old mask, the old list of programs) would be written back over the new values.
static void SettingsReplaced(ToolsState& s)
{
	s.core[0].loaded = s.core[1].loaded = false;
	s.progLoaded = s.snapLoaded = s.setLoaded = s.gpuAsked = false;
	s.progEdit = s.edit = -2;
	s.fav = ParseIds(core::Setting("ToolsFav", "1,5"));
	s.recent = ParseIds(core::Setting("ToolsRecent", ""));
	LoadOpt(s, true);
}

/// A game runs (taken by Toolbox or not): no disk work, and the window asks for less.
static bool GameOn(const ToolsState& s, const json::Value& shell)
{
	return shell["game_running"].Bool() || !s.d["running"].Str().empty();
}

static double CleanBytes(const ToolsState& s, const char* key)
{
	for (auto& p : s.cleanBytes)
		if (p.first == key) return p.second;
	return -1;
}

static void StartScan(ToolsState& s)
{
	s.scanned = true;
	if (!s.scanJob.Running()) s.scanJob.Start(bridge::Start("clean_scan"));
}

/// Takes the results of the cleanup jobs when they are ready.
static void PollClean(ToolsState& s)
{
	json::Value r;
	if (s.scanJob.Poll(r))
	{
		s.cleanBytes.clear();
		s.cleanWhere.clear();
		for (const json::Value& it : r["items"].Arr())
		{
			s.cleanBytes.emplace_back(it["id"].Str(), it["bytes"].Num());
			s.cleanWhere.emplace_back(it["id"].Str(), it["where"].Str());
		}
	}
	if (s.cleanJob.Poll(r))
	{
		if (r["ok"].Bool())
		{
			s.cleanNote = L::F("Freed {0}", {ui::Size((int64_t)r["freed"].Num())}) + (r["skipped"].Int() > 0 ? ". " + L::F("{0} files in use were left", {std::to_string(r["skipped"].Int())}) : "");
			for (auto& p : s.cleanBytes)
				if (p.first == s.cleanKey) p.second = r["bytes"].Num();
		}
		else s.cleanNote = r["error"].Str();
	}
}

static std::string ProfileJson(const ToolsState& s)
{
	std::string j = "{\"exe\":" + Q(s.game) + ",\"class\":" + Q(s.cCls.Key()) + ",\"io\":" + Q(s.cIo.Key()) + ",\"mem\":" + Q(s.cMem.Key()) + ",\"eco\":" + Q(s.cEco.Key()) +
	                ",\"boost\":" + Q(s.cBoost.Key()) + ",\"rules\":[";
	for (size_t i = 0; i < s.rules.size(); i++)
	{
		const Rule& r = s.rules[i];
		if (i) j += ',';
		j += "{\"title\":" + Q(r.title) + ",\"match\":" + Q(r.match) + ",\"pattern\":" + Q(r.pattern) + ",\"prio\":" + Q(r.prio) + ",\"boost\":" + Q(r.boost) +
		     ",\"ideal\":" + Q(r.ideal) + ",\"tid\":" + Q(r.tid) + ",\"enabled\":" + (r.enabled ? "true" : "false") + "}";
	}
	return j + "]}";
}

static bool SaveProfile(ToolsState& s)
{
	json::Value r = bridge::OptProfileSave(ProfileJson(s));
	s.err = r["ok"].Bool() ? "" : r["error"].Str();
	LoadOpt(s, true);
	return s.err.empty();
}

/// The state shown for a tool in the list and in its panel: text and the look of the 4 px mark (0 off, 1 on, 2 info).
/// Only from what the view already holds. 1.17.6-test9 asked the core here on every frame, later once a second on this
/// thread: the registry, snapshots.json and the whole Downloads folder, also during a game. Now a job reads it
/// (ToolsState::states).
static std::pair<std::string, int> StatusOf(const Tool& t, const ToolsState& s, const json::Value& shell, const json::Value& facts)
{
	const json::Value& st = s.states;
	const std::pair<std::string, int> wait{"\xE2\x80\xA6", 2};
	switch (t.kind)
	{
	case Kind::Game:
		if (!s.d["game_on"].Bool()) return {L::T("Off"), 0};
		if (!s.d["why"].Str().empty()) return {L::T("Attention"), 1};
		return {s.d["state"].Int() == 2 ? L::T("Working") : L::T("Waiting"), 1};
	case Kind::Sys:
		return s.d["sys_on"].Bool() ? std::make_pair(s.d["sys_active"].Bool() ? L::T("Working") : L::T("Waiting"), 1) : std::make_pair(L::T("Off"), 0);
	case Kind::Profile:
		return {s.game, 2};
	case Kind::Rules:
		return {L::F("{0} rules", {std::to_string(s.rules.size())}), 2};
	case Kind::Topo:
		return {std::to_string(facts["physical"].Int()) + "C / " + std::to_string(facts["logical"].Int()) + "T", 2};
	case Kind::Clean:
	{
		double b = CleanBytes(s, t.key);
		if (b < 0) return wait;
		return {ui::Size((int64_t)b), b > 0 ? 1 : 0};
	}
	case Kind::Rollback:
	{
		int n = shell["changed_count"].Int();
		return {L::F("{0} changed", {std::to_string(n)}), n > 0 ? 1 : 0};
	}
	case Kind::NvDriver:
	case Kind::Page:
		return {"", 2};
	default:
		break;
	}
	if (st.IsNull()) return wait;
	switch (t.kind)
	{
	case Kind::Mask:
	case Kind::Aff:
	{
		const json::Value& c = st["cores"];
		bool aff = t.kind == Kind::Aff;
		if (!c[aff ? "aff_on" : "sets_on"].Bool()) return {L::T("Off"), 0};
		if (c["waits"].Bool()) return {L::T("Waiting"), 1};   // the core tools act only while Game threads is on
		return {bridge::Ranges(c[aff ? "aff_mask" : "sets_mask"].U64()), 1};
	}
	case Kind::Journal:
	{
		int warn = st["journal_warn"].Int();
		return warn ? std::make_pair(L::F("{0} warnings", {std::to_string(warn)}), 1) : std::make_pair(L::F("{0} entries", {std::to_string(st["journal"].Int())}), 2);
	}
	case Kind::Snapshots:
		return {L::F("{0} saved", {std::to_string(st["snapshots"].Int())}), 2};
	case Kind::Startup:
		return {L::F("{0} on", {std::to_string(st["startup_on"].Int())}), 2};
	case Kind::Reserve:
	{
		const json::Value& r = st["reserve"];
		if (r["now"].Str().empty()) return {L::T("Off"), 0};
		return {r["now"].Str() + (r["pending"].Bool() ? " \xC2\xB7 " + L::T("after a restart") : ""), 1};
	}
	case Kind::Programs:
	{
		int n = st["programs"].Int();
		return {L::F("{0} programs", {std::to_string(n)}), n > 0 ? 1 : 2};
	}
	default:
		return {"", 2};
	}
}

/// Asks for the data that changes by itself, as jobs, and takes the answers. During a game: less often, and the states of
/// the list only after something was changed here.
static void PollReads(ToolsState& s, const json::Value& shell)
{
	json::Value r;
	double now = app::Now();
	bool game = GameOn(s, shell);
	// an answer asked for before the last change is thrown away: the change has loaded the new data itself
	if (s.optJob.Poll(r) && bridge::Edits() == s.optEdits && r.IsObj()) SetOpt(s, r, false);
	if (!s.optJob.Running() && now - s.lastTick > (game ? 5.0 : 1.0))
	{
		s.lastTick = now;
		s.optEdits = bridge::Edits();
		s.optJob.Start(bridge::StartGet("opt", bridge::Args().Add("exe", s.game)));
	}
	if (s.statesJob.Poll(r) && r.IsObj()) s.states = r;
	if (!s.statesJob.Running() && s.page < 0 && (s.statesAt < 0 || bridge::Edits() != s.statesEdits || (!game && now - s.statesAt > 10.0)))
	{
		s.statesAt = now;
		s.statesEdits = bridge::Edits();
		s.statesJob.Start(bridge::StartGet("tool_states"));
	}
	// the cleanup walks the disk: only where its sizes are shown, and never while a game runs
	const Tool* sel = Find(s.sel);
	bool shown = s.page < 0 && ((s.view == 0 && s.cat == "CLN") || (sel && sel->kind == Kind::Clean));
	if (shown && !s.scanned && !game) StartScan(s);
}

// ================================================================ header (the middle and the right of the top bar)

void Shell::DrawTopTools(ImRect r, float left, float right)
{
	ToolsState& s = TS(tools_);
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float line = std::max(1.0f, std::round(ui::S(1)));
	float cy = r.Min.y + (r.GetHeight() - line) / 2;
	// ---- right: settings, search
	{
		float b = std::round(ui::S(24));
		ImRect sr(ImVec2(std::round(right - b), std::round(cy - b / 2)), ImVec2(std::round(right), std::round(cy - b / 2) + b));
		bool hov = false;
		bool click = Hit("##settings", sr, &hov);
		chrome::AddHit(sr);
		ui::DrawBorder(dl, sr, ui::C("Pop"), ui::C(hov ? "Edge" : "Line2"), 1, ui::RadiusSm);
		ImU32 ic = ui::C(hov ? "Strong" : "Text");
		for (int i = 0; i < 3; i++)   // three sliders
		{
			float y = std::round(sr.Min.y + ui::S(7) + (float)i * ui::S(5));
			dl->AddLine(ImVec2(sr.Min.x + ui::S(6), y), ImVec2(sr.Max.x - ui::S(6), y), ic, ui::S(1.2f));
			float kx = sr.Min.x + ui::S(i == 1 ? 9 : 15);
			dl->AddCircleFilled(ImVec2(kx, y), ui::S(1.8f), ic);
		}
		ui::TipRect(sr, L::T("Settings and updates"), ImGui::GetID("##settip"));
		if (click)
		{
			s.page = (int)PageId::Settings;
			s.pageTool = 0;
			Show(s.page);
		}
		right = sr.Min.x - ui::S(12);
		std::string label = L::T("Search");
		ImVec2 ts = ui::Measure(ui::Face::Ui, ui::Weight::Normal, 12, label);
		ImVec2 ks = ui::LblSize("Ctrl K", 10, 0.04f);
		float w = std::round(ui::S(10) + ui::S(14) + ui::S(8) + ts.x + ui::S(10) + ks.x + ui::S(10) + ui::S(8));
		float h = std::round(ui::S(30));
		ImRect br(ImVec2(std::round(right - w), std::round(cy - h / 2)), ImVec2(std::round(right), std::round(cy - h / 2) + h));
		if (br.Min.x > left + ui::S(260))
		{
			click = Hit("##search", br, &hov);
			chrome::AddHit(br);
			ui::DrawBorder(dl, br, hov ? ui::C("Panel") : ui::C("None"), ui::C("Line2"), 1, ui::RadiusCtl);
			ImVec2 c(br.Min.x + ui::S(10) + ui::S(6), br.GetCenter().y - ui::S(1));
			dl->AddCircle(c, ui::S(4.5f), ui::C("Dim"), 0, ui::S(1.4f));
			dl->AddLine(c + ui::S(3.4f, 3.4f), c + ui::S(7, 7), ui::C("Dim"), ui::S(1.4f));
			float x = br.Min.x + ui::S(10) + ui::S(14) + ui::S(8);
			ui::TextAt(dl, ImVec2(x, br.GetCenter().y - ts.y / 2), ui::Face::Ui, ui::Weight::Normal, 12, ui::C("Dim"), label);
			ImRect kr(ImVec2(br.Max.x - ui::S(8) - ks.x - ui::S(10), br.GetCenter().y - ui::S(9)), ImVec2(br.Max.x - ui::S(8), br.GetCenter().y + ui::S(9)));
			ui::DrawBorder(dl, kr, ui::C("Panel"), ui::C("Line2"), 1, ui::RadiusSm);
			ui::LblAt(dl, ImVec2(kr.Min.x + ui::S(5), kr.GetCenter().y - ks.y / 2), "Ctrl K", ui::C("Text"), 10, 0.04f);
			if (click) { s.palette = true; s.query.clear(); s.hit = 0; }
			right = br.Min.x - ui::S(16);
		}
	}
	// ---- the three views, centred between the brand and the right side
	int total = kToolCount;
	const std::string names[3] = {L::T("Tools"), L::T("Favorites"), L::T("Recent")};
	const int counts[3] = {total, (int)s.fav.size(), (int)s.recent.size()};
	float widths[3], sum = 0;
	for (int i = 0; i < 3; i++)
	{
		widths[i] = ui::LblSize(names[i], 11, 0.12f).x + ui::S(7) + ui::LblSize(std::to_string(counts[i]), 10, 0.12f).x + ui::S(28);
		sum += widths[i];
	}
	float x = std::max(left + ui::S(20), std::round((r.Min.x + r.Max.x) / 2 - sum / 2));
	if (x + sum > right) x = std::max(left + ui::S(12), right - sum);
	for (int i = 0; i < 3; i++)
	{
		ImRect tr(ImVec2(std::round(x), r.Min.y), ImVec2(std::round(x + widths[i]), r.Max.y - line));
		if (tr.Max.x > right + 1) break;
		bool hov = false;
		ImGui::PushID(i);
		bool click = Hit("##view", tr, &hov);
		ImGui::PopID();
		chrome::AddHit(tr);
		bool on = s.view == i && s.page < 0;
		ImVec2 ns = ui::LblSize(names[i], 11, 0.12f);
		float tx = tr.Min.x + ui::S(14);
		ui::LblAt(dl, ImVec2(tx, cy - ns.y / 2), names[i], ui::C(on ? "Strong" : hov ? "Text" : "Dim"), 11, 0.12f);
		ui::LblAt(dl, ImVec2(tx + ns.x + ui::S(7), cy - ns.y / 2 + ui::S(1)), std::to_string(counts[i]), ui::C("Faint"), 10, 0.12f, ui::Weight::Normal);
		if (on) dl->AddRectFilled(ImVec2(tr.Min.x + ui::S(10), r.Max.y - line - std::round(ui::S(2)) + line), ImVec2(tr.Max.x - ui::S(10), r.Max.y), ui::C("Accent"));
		if (click)
		{
			s.view = i;
			s.page = -1;
		}
		x += widths[i];
	}
}

// ================================================================ the three panes

void Shell::DrawTools(ImRect r)
{
	ToolsState& s = TS(tools_);
	if (!s.loaded)
	{
		s.loaded = true;
		s.fav = ParseIds(core::Setting("ToolsFav", "1,5"));
		s.recent = ParseIds(core::Setting("ToolsRecent", ""));
		LoadOpt(s, true);
	}
	PollReads(s, state_);
	PollClean(s);
	if (ImGui::IsKeyChordPressed(ImGuiMod_Ctrl | ImGuiKey_K)) { s.palette = true; s.query.clear(); s.hit = 0; }
	// Esc: back from a page to the list, then the detail panel closes (an open list, a text field and the search take it first)
	else if (!s.palette && ImGui::IsKeyPressed(ImGuiKey_Escape, false) && !ImGui::GetIO().WantTextInput && !ImGui::IsPopupOpen("", ImGuiPopupFlags_AnyPopupId | ImGuiPopupFlags_AnyPopupLevel))
	{
		if (s.page >= 0 && s.nvOverlay) s.nvOverlay = 0;
		else if (s.page >= 0) s.page = -1;
		else s.sel = 0;
	}
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float line = std::max(1.0f, std::round(ui::S(1)));
	float footH = std::round(ui::S(30));
	ImRect foot(ImVec2(r.Min.x, r.Max.y - footH), r.Max);
	ImRect body(r.Min, ImVec2(r.Max.x, foot.Min.y));
	float sideW = std::round(ui::S(200));
	bool detail = s.sel != 0 && s.page < 0;
	float detailW = detail ? std::round(ui::S(320)) : 0;
	if (body.GetWidth() < sideW + detailW + ui::S(420)) detailW = detail ? std::round(ui::S(300)) : 0;
	ImRect side(body.Min, ImVec2(body.Min.x + sideW, body.Max.y));
	ImRect det(ImVec2(body.Max.x - detailW, body.Min.y), body.Max);
	ImRect mid(ImVec2(side.Max.x, body.Min.y), ImVec2(det.Min.x, body.Max.y));
	dl->AddRectFilled(ImVec2(side.Max.x - line, side.Min.y), side.Max, ui::C("Line"));
	if (detail) dl->AddRectFilled(det.Min, ImVec2(det.Min.x + line, det.Max.y), ui::C("Line"));
	dl->AddRectFilled(foot.Min, ImVec2(foot.Max.x, foot.Min.y + line), ui::C("Line"));

	// ---------------------------------------------------------------- the index
	{
		ui::LblAt(dl, ImVec2(side.Min.x + ui::S(14), side.Min.y + ui::S(22)), "01 \xE2\x80\x94 " + L::T("Sections"), ui::C("Dim"));
		float y = side.Min.y + ui::S(44);
		for (int i = 0; i < kCatCount; i++)
		{
			const char* id = kCats[i][0];
			int cnt = 0;
			for (const Tool& t : kTools) cnt += std::string(id) == "ALL" || std::string(t.cat) == id;
			ImRect row(ImVec2(side.Min.x, std::round(y)), ImVec2(side.Max.x - line, std::round(y + ui::S(32))));
			bool cur = s.page < 0 && s.view == 0 && s.cat == id;
			bool hov = false;
			ImGui::PushID(100 + i);
			bool click = Hit("##cat", row, &hov);
			ImGui::PopID();
			if (cur || hov) dl->AddRectFilled(row.Min, row.Max, ui::C("Panel2"));
			if (cur) dl->AddRectFilled(row.Min, ImVec2(row.Min.x + std::round(ui::S(2)), row.Max.y), ui::C("Accent"));
			float cyr = row.GetCenter().y;
			ui::LblAt(dl, ImVec2(row.Min.x + ui::S(14), cyr - ui::FontPx(ui::Face::Mono, 10) / 2), Pad(i), ui::C("Faint"), 10, 0.0f, ui::Weight::Normal);
			std::string name = L::T(kCats[i][1]);
			ImVec2 ns = ui::Measure(ui::Face::Ui, ui::Weight::Normal, 13, name);
			ui::TextAt(dl, ImVec2(row.Min.x + ui::S(46), cyr - ns.y / 2), ui::Face::Ui, ui::Weight::Normal, 13, ui::C(cur ? "Strong" : "Text"), name, row.GetWidth() - ui::S(46) - ui::S(34));
			std::string c = std::to_string(cnt);
			ImVec2 cs = ui::LblSize(c, 10, 0.0f);
			ui::LblAt(dl, ImVec2(row.Max.x - ui::S(12) - cs.x, cyr - cs.y / 2), c, ui::C("Faint"), 10, 0.0f, ui::Weight::Normal);
			if (click)
			{
				s.cat = id;
				s.view = 0;
				s.page = -1;
			}
			y += ui::S(32);
		}
		// the session block at the bottom
		float sy = side.Max.y - ui::S(96);
		dl->AddRectFilled(ImVec2(side.Min.x, sy), ImVec2(side.Max.x - line, sy + line), ui::C("Line"));
		ui::LblAt(dl, ImVec2(side.Min.x + ui::S(14), sy + ui::S(14)), "02 \xE2\x80\x94 " + L::T("Session"), ui::C("Dim"));
		bool working = state_["state"].Int() == 2;
		std::string game = working ? state_["game_exe"].Str() : s.d["running"].Str();
		double age = state_["applied_age_s"].Num(-1);
		const std::string keys[3] = {L::T("Game"), L::T("Running"), L::T("Threads")};
		const std::string vals[3] = {game.empty() ? "\xE2\x80\x94" : game, working && age >= 0 ? ui::Elapsed(age) : "\xE2\x80\x94", std::to_string(working ? state_["threads"].Int() : 0)};
		for (int i = 0; i < 3; i++)
		{
			float ry = sy + ui::S(36) + (float)i * ui::S(19);
			ui::LblAt(dl, ImVec2(side.Min.x + ui::S(14), ry), keys[i], ui::C("Dim"), 10, 0.08f, ui::Weight::Normal);
			ImVec2 vs = ui::LblSize(vals[i], 10, 0.08f);
			float vx = side.Max.x - line - ui::S(14) - vs.x;
			ui::LblAt(dl, ImVec2(vx, ry), vals[i], ui::C("Strong"), 10, 0.08f, ui::Weight::Normal);
			if (i == 0 && working) dl->AddRectFilled(ImVec2(vx - ui::S(11), ry + ui::S(3)), ImVec2(vx - ui::S(7), ry + ui::S(7)), ui::C("Accent"));
		}
	}

	// ---------------------------------------------------------------- the middle: a tool's page, or the list
#ifdef DOS_UI_SHOT
	{
		// screenshots only: DOS_SHOT_TOOLPAGE=gpu opens the overclock window at once
		static bool once = false;
		const char* tp = getenv("DOS_SHOT_TOOLPAGE");
		if (!once && tp && std::string(tp) == "nvidia")
		{
			once = true;
			s.page = (int)PageId::NvDriver;
			s.pageTool = 24;
			s.sel = 0;
		}
		if (!once && tp && std::string(tp) == "settings")
		{
			once = true;
			s.page = (int)PageId::Settings;
			s.pageTool = 0;
			s.sel = 0;
		}
		if (!once && tp && std::string(tp) == "gpu")
		{
			once = true;
			s.page = (int)PageId::Gpu;
			s.pageTool = 18; // Graphics card
			s.sel = 0;
		}
	}
#endif
	if (s.page >= 0)
	{
		const Tool* pt = Find(s.pageTool);
		std::string title = pt ? L::T(pt->name) : L::T("Parameters");
		float x0 = mid.Min.x + ui::S(24), x1 = mid.Max.x - ui::S(24);
		ui::LblAt(dl, ImVec2(x0, mid.Min.y + ui::S(26)), "03 \xE2\x80\x94 " + (pt ? CatName(pt->cat) : L::T("Parameters")), ui::C("Dim"));
		ImVec2 hs = ui::Measure(ui::Face::Ui, ui::Weight::Medium, 30, title);
		ui::TextAt(dl, ImVec2(x0, mid.Min.y + ui::S(44)), ui::Face::Ui, ui::Weight::Medium, 30, ui::C("Strong"), title, x1 - x0 - ui::S(170));
		// back to the list; Settings and Updates switch between themselves
		ImGui::SetCursorScreenPos(ImVec2(x1 - ui::S(160), mid.Min.y + ui::S(46)));
		{
			ui::Box bx(x1 - ui::S(160), x1);
			ui::ButtonStyle b = ui::BtnStyle(0);
			b.width = 160;
			b.margin = ui::Thick(0);
			if (ui::Button(L::T("Back to the list") + "##back", b)) s.page = -1;
		}
		float top = mid.Min.y + ui::S(44) + hs.y + ui::S(18);
		dl->AddRectFilled(ImVec2(mid.Min.x, top - ui::S(1)), ImVec2(mid.Max.x, top - ui::S(1) + line), ui::C("Line"));
		if (!pt)
		{
			// Settings: one block of three columns in the look of the tools view (no old page behind it)
			if (s.page >= 0) DrawSettingsBlock(ImRect(ImVec2(mid.Min.x, top), mid.Max));
		}
		else if (s.page == (int)PageId::Gpu)
		{
			// the overclock window: its own three columns in the look of the tools view
			DrawGpuWindow(ImRect(ImVec2(mid.Min.x, top), mid.Max));
		}
		else if (s.page == (int)PageId::NvDriver)
		{
			DrawNvWindow(ImRect(ImVec2(mid.Min.x, top), mid.Max));
		}
		else if (s.page >= 0)
		{
			if (current_ != s.page) Show(s.page);
			DrawPage(ImRect(ImVec2(x0, top + ui::S(16)), ImVec2(x1, mid.Max.y - ui::S(8))));
		}
	}
	else
	{
		std::vector<const Tool*> list;
		if (s.view == 1)
		{
			for (const Tool& t : kTools)
				if (Has(s.fav, t.id)) list.push_back(&t);
		}
		else if (s.view == 2)
		{
			for (int id : s.recent)
				if (const Tool* t = Find(id)) list.push_back(t);
		}
		else
		{
			for (const Tool& t : kTools)
				if (s.cat == "ALL" || s.cat == t.cat) list.push_back(&t);
		}
		float x0 = mid.Min.x + ui::S(24), x1 = mid.Max.x - ui::S(24);
		std::string crumb = "03 \xE2\x80\x94 " + (s.view == 1 ? L::T("Favorites") : s.view == 2 ? L::T("Recent") : L::T("Tools") + (s.cat == "ALL" ? "" : " / " + CatName(s.cat.c_str())));
		ui::LblAt(dl, ImVec2(x0, mid.Min.y + ui::S(26)), crumb, ui::C("Dim"));
		std::string title = s.view == 1 ? L::T("Favorites") : s.view == 2 ? L::T("Recent") : s.cat == "ALL" ? L::T("Tools") : CatName(s.cat.c_str());
		ImVec2 hs = ui::Measure(ui::Face::Ui, ui::Weight::Medium, 38, title);
		ui::TextAt(dl, ImVec2(x0, mid.Min.y + ui::S(42)), ui::Face::Ui, ui::Weight::Medium, 38, ui::C("Strong"), title, x1 - x0);
		float suby = mid.Min.y + ui::S(42) + hs.y + ui::S(8);
		ui::LblAt(dl, ImVec2(x0, suby), L::F("{0} tools", {std::to_string(list.size())}) + "  \xC2\xB7  " + L::F("{0} sections", {std::to_string(kCatCount - 1)}), ui::C("Dim"), 10, 0.12f, ui::Weight::Normal);
		float headTop = suby + ui::S(10) + ui::S(18);
		dl->AddRectFilled(ImVec2(mid.Min.x, headTop), ImVec2(mid.Max.x, headTop + line), ui::C("Line"));
		// the column captions: number, tool, section, state, star
		float cNum = x0, cName = x0 + ui::S(56), cStar = x1 - ui::S(24), cSt = cStar - ui::S(120), cCat = cSt - ui::S(84);
		float hy = headTop + line + ui::S(12);
		ui::LblAt(dl, ImVec2(cNum, hy), "\xE2\x84\x96", ui::C("Dim"), 9);
		ui::LblAt(dl, ImVec2(cName, hy), L::T("Tool"), ui::C("Dim"), 9);
		ui::LblAt(dl, ImVec2(cCat, hy), L::T("Section"), ui::C("Dim"), 9);
		ui::LblAt(dl, ImVec2(cSt, hy), L::T("State"), ui::C("Dim"), 9);
		float listTop = headTop + line + ui::S(34);
		dl->AddRectFilled(ImVec2(mid.Min.x, listTop - line), ImVec2(mid.Max.x, listTop), ui::C("Line"));
		ImGui::SetCursorScreenPos(ImVec2(mid.Min.x, listTop));
		ImGui::BeginChild("##tools", ImVec2(mid.GetWidth(), mid.Max.y - listTop), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
		ImDrawList* ld = ImGui::GetWindowDrawList();
		int open = 0, starToggle = 0;
		for (size_t i = 0; i < list.size(); i++)
		{
			const Tool& t = *list[i];
			ImGui::PushID(t.id);
			ImVec2 p = ImGui::GetCursorScreenPos();
			ImRect row(ImVec2(mid.Min.x, p.y), ImVec2(mid.Max.x, p.y + std::round(ui::S(56))));
			ImGui::Dummy(ImVec2(1, row.GetHeight()));
			ImVec2 after = ImGui::GetCursorScreenPos();
			ImRect starR(ImVec2(cStar - ui::S(6), row.Min.y + ui::S(14)), ImVec2(cStar + ui::S(22), row.Max.y - ui::S(14)));
			bool sh = false;
			if (Hit("##star", starR, &sh)) starToggle = t.id;
			bool hov = false;
			if (!sh && Hit("##row", ImRect(row.Min, ImVec2(starR.Min.x, row.Max.y)), &hov)) open = t.id;
			bool sel = s.sel == t.id;
			if (sel) ld->AddRectFilled(row.Min, row.Max, ui::C("Panel"));
			else if (hov) ld->AddRectFilled(row.Min, row.Max, ui::C("Panel2"));
			if (sel) ld->AddRectFilled(row.Min, ImVec2(row.Min.x + std::round(ui::S(2)), row.Max.y), ui::C("Strong"));
			float cyr = row.GetCenter().y;
			ui::LblAt(ld, ImVec2(cNum, cyr - ui::FontPx(ui::Face::Mono, 11) / 2), Pad(t.id), ui::C("Faint"), 11, 0.0f, ui::Weight::Normal);
			float nameW = cCat - cName - ui::S(16);
			ui::TextFit(ld, ImVec2(cName, row.Min.y + ui::S(11)), ui::Face::Ui, ui::Weight::Medium, 14, ui::C("Strong"), L::T(t.name), nameW, ImGui::GetID("##n"));
			ui::TextFit(ld, ImVec2(cName, row.Min.y + ui::S(31)), ui::Face::Ui, ui::Weight::Normal, 11, ui::C("Dim"), L::T(t.desc), nameW, ImGui::GetID("##d"));
			ui::LblAt(ld, ImVec2(cCat, cyr - ui::FontPx(ui::Face::Mono, 10) / 2), t.cat, ui::C("Dim"), 10, 0.12f);
			auto st = StatusOf(t, s, state_, facts_);
			if (!st.first.empty())
			{
				float sq = std::round(ui::S(4));
				ImVec2 q(std::round(cSt), std::round(cyr - sq / 2));
				if (st.second == 1) ld->AddRectFilled(q, q + ImVec2(sq, sq), ui::C("Strong"));
				else if (st.second == 0) ld->AddRectFilled(q, q + ImVec2(sq, sq), ui::C("Edge"));
				else ld->AddRect(q, q + ImVec2(sq, sq), ui::C("Edge"));
				ui::LblAt(ld, ImVec2(cSt + ui::S(11), cyr - ui::FontPx(ui::Face::Mono, 10) / 2), st.first, ui::C("Dim"), 10, 0.06f, ui::Weight::Normal, cStar - ui::S(14) - (cSt + ui::S(11)));
			}
			bool fav = Has(s.fav, t.id);
			Star(ld, ImVec2(cStar + ui::S(8), cyr), ui::S(6), fav, ui::C(fav ? "Strong" : sh ? "Text" : "Dim"));
			ld->AddRectFilled(ImVec2(row.Min.x, row.Max.y - line), row.Max, ui::C("Hair"));
			ImGui::SetCursorScreenPos(after);
			ImGui::PopID();
		}
		if (list.empty())
		{
			ImGui::SetCursorScreenPos(ImVec2(x0, listTop + ui::S(28)));
			ui::Box bx(x0, x1);
			ui::Text(s.view == 1 ? L::T("No favorites yet: press the star of a tool.") : L::T("Nothing was opened yet."), 0, "Dim", false, true);
		}
		ImGui::EndChild();
		if (starToggle)
		{
			if (Has(s.fav, starToggle)) s.fav.erase(std::remove(s.fav.begin(), s.fav.end(), starToggle), s.fav.end());
			else s.fav.push_back(starToggle);
			core::SetSetting("ToolsFav", JoinIds(s.fav));
		}
		if (open) OpenTool(open);
	}

	// ---------------------------------------------------------------- the detail panel
	if (detail) DrawToolDetail(ImRect(ImVec2(det.Min.x + line, det.Min.y), det.Max));

	// ---------------------------------------------------------------- the status line
	{
		float fy = foot.GetCenter().y - ui::FontPx(ui::Face::Mono, 10) / 2 + line / 2;
		ui::LblAt(dl, ImVec2(foot.Min.x + ui::S(16), fy), L::F("{0} tools", {std::to_string(kToolCount)}) + "  \xC2\xB7  " + L::F("{0} sections", {std::to_string(kCatCount - 1)}), ui::C("Dim"), 10, 0.08f, ui::Weight::Normal);
		double age = state_["applied_age_s"].Num(-1);
		std::string midText = state_["state"].Int() == 2 && age >= 0 ? L::F("Applied {0} ago", {ui::Elapsed(age)}) : pillWord_;
		ImVec2 ms = ui::LblSize(midText, 10, 0.08f);
		ui::LblAt(dl, ImVec2(std::round(foot.GetCenter().x - ms.x / 2), fy), midText, ui::C("Dim"), 10, 0.08f, ui::Weight::Normal);
		std::string rightText = "Domain OS Toolbox  \xC2\xB7  " + facts_["version"].Str();
		ImVec2 rs = ui::LblSize(rightText, 10, 0.08f);
		ui::LblAt(dl, ImVec2(foot.Max.x - ui::S(16) - rs.x, fy), rightText, ui::C("Dim"), 10, 0.08f, ui::Weight::Normal);
	}
	DrawErrors(body);
	DrawPalette(body);
}

// ================================================================ errors

/// The errors since the last look, in a strip over the bottom of the window. (Before 2.1.1-test7 a message box: it stopped
/// the window's whole loop, and with the window in the tray it could open behind everything else.)
void Shell::DrawErrors(ImRect body)
{
	if (errors_.empty()) return;
	const size_t show = 3;
	size_t from = errors_.size() > show ? errors_.size() - show : 0;
	float w = std::min(ui::S(760), body.GetWidth() - ui::S(48)), btnW = ui::S(130), textW = w - btnW - ui::S(48);
	std::string text;
	for (size_t i = from; i < errors_.size(); i++) text += (text.empty() ? "" : "\n") + errors_[i].first + "  " + errors_[i].second;
	if (from) text += "\n" + L::F("…and {0} earlier", {std::to_string(from)});
	ImVec2 ts = ui::Measure(ui::Face::Ui, ui::Weight::Normal, 12, text, textW);
	float textH = std::min(ts.y, ui::S(160)), h = std::max(textH + ui::S(44), ui::S(84));
	ImRect r(ImVec2(std::round(body.GetCenter().x - w / 2), std::round(body.Max.y - ui::S(42) - h)), ImVec2(std::round(body.GetCenter().x + w / 2), std::round(body.Max.y - ui::S(42))));
	ImGui::SetNextWindowPos(r.Min);
	ImGui::SetNextWindowSize(r.GetSize());
	ImGui::PushStyleColor(ImGuiCol_WindowBg, ui::C4("Bg"));
	ImGui::Begin("##errors", nullptr, ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_NoFocusOnAppearing);
	ImGui::PopStyleColor();
	if (!ImGui::IsPopupOpen("", ImGuiPopupFlags_AnyPopupId | ImGuiPopupFlags_AnyPopupLevel)) ImGui::BringWindowToDisplayFront(ImGui::GetCurrentWindow());
	ui::PushFont(ui::Face::Ui, ui::Weight::Normal, ui::FsBody);
	ImDrawList* dl = ImGui::GetWindowDrawList();
	ui::DrawBorder(dl, r, ui::C("WarnSoft"), ui::C("Error"), 1, ui::S(ui::RadiusSm));
	ui::LblAt(dl, r.Min + ui::S(16, 12), L::T("Error"), ui::C("Error"), 10, 0.12f);
	dl->PushClipRect(r.Min, ImVec2(r.Max.x, r.Max.y - ui::S(6)), true);
	ui::TextAt(dl, r.Min + ui::S(16, 30), ui::Face::Ui, ui::Weight::Normal, 12, ui::C("Strong"), text, 0, textW);
	dl->PopClipRect();
	float bx = r.Max.x - ui::S(12) - btnW;
	ui::ButtonStyle b = ui::BtnStyle(0);
	b.width = btnW / ui::Dpi();
	b.height = 28;
	b.margin = ui::Thick(0);
	bool journal, close;
	ImGui::SetCursorScreenPos(ImVec2(bx, r.Min.y + ui::S(12)));
	{
		ui::Box box(bx, r.Max.x);
		journal = ui::Button(L::T("Action journal") + "##errjournal", b);
	}
	ImGui::SetCursorScreenPos(ImVec2(bx, r.Min.y + ui::S(46)));
	{
		ui::Box box(bx, r.Max.x);
		close = ui::Button(L::T("Close") + "##errclose", b);
	}
	ui::PopFont();
	ImGui::End();
	if (journal) OpenTool(22);
	if (journal || close) errors_.clear();
}

#ifdef DOS_UI_SHOT
std::vector<int> Shell::ToolIds()
{
	std::vector<int> v;
	for (const Tool& t : kTools) v.push_back(t.id);
	return v;
}
#endif

bool Shell::GameRuns() const
{
	return tools_ ? GameOn(*(const ToolsState*)tools_, state_) : state_["game_running"].Bool();
}

void Shell::OpenTool(int id)
{
	ToolsState& s = TS(tools_);
	const Tool* t = Find(id);
	if (!t) return;
	s.sel = id;
	if (s.cleanKey != t->key) s.cleanNote.clear();
	s.edit = -2;
	s.confirmSys = false;
	s.addOpen = false;
	s.err.clear();
	s.recent.erase(std::remove(s.recent.begin(), s.recent.end(), id), s.recent.end());
	s.recent.insert(s.recent.begin(), id);
	if (s.recent.size() > 8) s.recent.resize(8);
	core::SetSetting("ToolsRecent", JoinIds(s.recent));
	s.page = -1;
}

// ================================================================ the detail panel

namespace {

void Sec(const std::string& label)
{
	// A section of the panel: a hairline, then the label.
	ImRect r = ui::Place(ImVec2(ui::AvailW(), std::max(1.0f, std::round(ui::S(1)))), ui::Thick(0, 20, 0, 14));
	ImGui::GetWindowDrawList()->AddRectFilled(r.Min, r.Max, ui::C("Line"));
	ui::Lbl(label, "Dim", ui::Thick(0, 0, 0, 12));
}

void MetaRow(const std::string& k, const std::string& v)
{
	float w = ui::AvailW();
	ImRect r = ui::Place(ImVec2(w, std::round(ui::S(19))));
	ImDrawList* dl = ImGui::GetWindowDrawList();
	ImVec2 ks = ui::LblSize(k, 10, 0.06f), vs = ui::LblSize(v, 10, 0.06f);
	float y = r.GetCenter().y - ks.y / 2;
	ui::LblAt(dl, ImVec2(r.Min.x, y), k, ui::C("Dim"), 10, 0.06f, ui::Weight::Normal);
	float vx = std::max(r.Min.x + ks.x + ui::S(16), r.Max.x - vs.x);
	ui::LblAt(dl, ImVec2(vx, y), v, ui::C("Strong"), 10, 0.06f, ui::Weight::Normal, r.Max.x - vx);
	float dotY = std::round(r.GetCenter().y + ui::S(3));
	for (float x = r.Min.x + ks.x + ui::S(8); x < vx - ui::S(8); x += ui::S(3)) dl->AddRectFilled(ImVec2(std::round(x), dotY), ImVec2(std::round(x) + 1, dotY + 1), ui::C("T5"));
}

/// A row "name ........ control": the name at the left; the caller places the control at the right edge.
ImRect CtlRow(const std::string& k, float ctlW)
{
	float w = ui::AvailW();
	ImRect r = ui::Place(ImVec2(w, std::round(ui::S(40))));
	ImVec2 ts = ui::Measure(ui::Face::Ui, ui::Weight::Normal, 12, k);
	ui::TextFit(ImGui::GetWindowDrawList(), ImVec2(r.Min.x, r.GetCenter().y - ts.y / 2), ui::Face::Ui, ui::Weight::Normal, 12, ui::C("Text"), k, std::max(0.0f, w - ui::S(ctlW) - ui::S(12)), ImGui::GetID(k.c_str()));
	return r;
}

bool ComboAt(ImRect row, ui::Combo& c, const char* id)
{
	ImVec2 save = ImGui::GetCursorScreenPos();
	float w = ui::S(c.width), h = ui::S(c.height);
	ImGui::SetCursorScreenPos(ImVec2(std::round(row.Max.x - w), std::round(row.GetCenter().y - h / 2)));
	bool ch;
	{
		ui::Box bx(row.Max.x - w, row.Max.x);
		ch = c.Draw(id);
	}
	ImGui::SetCursorScreenPos(save);
	return ch;
}

bool SwitchAt(ImRect row, const char* id, bool on, bool enabled = true)
{
	ImVec2 save = ImGui::GetCursorScreenPos();
	ImGui::SetCursorScreenPos(ImVec2(std::round(row.Max.x - ui::S(34)), std::round(row.GetCenter().y - ui::S(10))));
	bool c;
	{
		ui::Box bx(row.Max.x - ui::S(34), row.Max.x);
		c = Switch(id, on, enabled);
	}
	ImGui::SetCursorScreenPos(save);
	return c;
}

void Stats(const std::vector<std::pair<std::string, std::string>>& items)
{
	int n = (int)items.size();
	float w = ui::AvailW();
	float h = std::round(ui::S(52));
	ImRect r = ui::Place(ImVec2(w, h));
	ImDrawList* dl = ImGui::GetWindowDrawList();
	ui::DrawBorder(dl, r, ui::C("Bg"), ui::C("Line"), 1, 0);
	float cw = w / (float)n;
	for (int i = 0; i < n; i++)
	{
		float x = r.Min.x + cw * (float)i;
		if (i) dl->AddRectFilled(ImVec2(std::round(x), r.Min.y), ImVec2(std::round(x) + 1, r.Max.y), ui::C("Line"));
		ui::LblAt(dl, ImVec2(x + ui::S(12), r.Min.y + ui::S(11)), items[(size_t)i].first, ui::C("Dim"), 9, 0.12f, ui::Weight::Medium, cw - ui::S(18));
		ui::TextFit(dl, ImVec2(x + ui::S(12), r.Min.y + ui::S(27)), ui::Face::Mono, ui::Weight::Normal, 14, ui::C("Strong"), items[(size_t)i].second, cw - ui::S(18), ImGui::GetID(("##stat" + std::to_string(i)).c_str()));
	}
}

void NoteBox(const std::string& text)
{
	ui::BeginPanel(ui::Thick(12, 10, 12, 10), false, ui::Thick(0, 12, 0, 0));
	ui::TextStyle st;
	st.size = 11;
	st.brush = "Dim";
	st.wrap = true;
	ui::TextEx(text, st);
	ui::EndPanel();
}

/// The bin of a list row; true when it was clicked twice: the first click asks (amber), a double click is no answer.
/// `target` = what goes: after the list changed under the mouse it is another question.
bool BinIcon(ImRect dr, const std::string& target)
{
	ImDrawList* dl = ImGui::GetWindowDrawList();
	ui::ConfirmState& c = ui::Confirming(ImGui::GetID("##delq"));
	bool armed = c.Armed(app::Now(), ImGui::GetFrameCount(), target), hov = false;
	bool yes = Hit("##del", dr, &hov) && c.Click(app::Now());
	if (c.armed) app::WakeIn((int)(ui::ConfirmState::Hold * 1000) + 10);
	if (armed) ui::DrawBorder(dl, dr, ui::C("WarnSoft"), ui::C("Warn"), 1, ui::S(ui::RadiusSm));
	else if (hov) dl->AddRectFilled(dr.Min, dr.Max, ui::C("Pop"), ui::S(ui::RadiusSm));
	ui::TipRect(dr, armed ? L::T("Click again to confirm") : L::T("Delete"), ImGui::GetID("##deltip"));
	ImU32 col = ui::C(armed ? "Warn" : hov ? "Error" : "Dim");
	ImVec2 m = dr.GetCenter();
	dl->AddRect(m + ui::S(-3.5f, -2.5f), m + ui::S(3.5f, 5), col, ui::S(1), 0, ui::S(1.2f));
	dl->AddLine(m + ui::S(-5, -3.5f), m + ui::S(5, -3.5f), col, ui::S(1.2f));
	dl->AddLine(m + ui::S(-1.5f, -5), m + ui::S(1.5f, -5), col, ui::S(1.2f));
	return yes;
}

/// The two small icon buttons of a list row: edit (a pen) and delete (a bin, asks first). Returns 1 for edit, 2 for
/// delete.
int RowIcons(ImRect r, float top, const std::string& target)
{
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float x = r.Max.x - ui::S(52);
	ImRect er(ImVec2(x, r.Min.y + ui::S(top)), ImVec2(x + ui::S(24), r.Min.y + ui::S(top + 24)));
	ImRect dr(ImVec2(x + ui::S(28), r.Min.y + ui::S(top)), ImVec2(x + ui::S(52), r.Min.y + ui::S(top + 24)));
	bool eh = false;
	int res = 0;
	if (Hit("##edit", er, &eh)) res = 1;
	if (BinIcon(dr, target)) res = 2;
	if (eh) dl->AddRectFilled(er.Min, er.Max, ui::C("Pop"), ui::S(ui::RadiusSm));
	ImU32 c = ui::C(eh ? "Strong" : "Dim");
	ImVec2 a = er.GetCenter() + ui::S(-4, 4), b = er.GetCenter() + ui::S(4, -4);
	dl->AddLine(a, b, c, ui::S(1.6f));
	dl->AddLine(a + ui::S(-1.5f, 1.5f), a + ui::S(1.5f, 1.5f), c, ui::S(1.2f));
	return res;
}

/// A line of a check: a small square (filled when it holds) and the text.
void Cons(bool ok, const std::string& text)
{
	ImDrawList* dl = ImGui::GetWindowDrawList();
	ImVec2 p = ImGui::GetCursorScreenPos();
	float q = std::round(ui::S(7));
	ImVec2 a(p.x, std::round(p.y + ui::S(5)));
	if (ok) dl->AddRectFilled(a, a + ImVec2(q, q), ui::C("Accent"));
	else dl->AddRect(a, a + ImVec2(q, q), ui::C("Warn"));
	ui::Text(text, 11.5f, ok ? "Text" : "Warn", false, true, ui::Thick(16, 0, 0, 6));
}

/// Two mono values in a well: "MASK 0x3FFF ........ APPLIED 0xFFFF".
void Readout(const std::string& left, const std::string& right)
{
	ImRect r = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(30))), ui::Thick(0, 10, 0, 6));
	ImDrawList* dl = ImGui::GetWindowDrawList();
	ui::DrawBorder(dl, r, ui::C("Well"), ui::C("Line"), 1, ui::S(ui::RadiusSm));
	float y = r.GetCenter().y - ui::LblSize(left, 10, 0.06f).y / 2;
	ui::LblAt(dl, ImVec2(r.Min.x + ui::S(10), y), left, ui::C("Strong"), 10, 0.06f, ui::Weight::Normal);
	ImVec2 rs = ui::LblSize(right, 10, 0.06f);
	ui::LblAt(dl, ImVec2(r.Max.x - ui::S(10) - rs.x, y), right, ui::C("Dim"), 10, 0.06f, ui::Weight::Normal);
}

std::string Hex(uint64_t m)
{
	char b[32];
	snprintf(b, sizeof b, "0x%llX", (unsigned long long)m);
	return b;
}

/// The grid of cores: a cell per core with a button per thread; `marks` = processors with a device interrupt.
/// Returns the processor that was clicked, -1 for none.
int CoreGrid(const json::Value& topo, uint64_t mask, uint64_t marks)
{
	struct CoreCell {
		int core;
		std::vector<int> lps;
	};
	std::vector<CoreCell> cells;
	for (const auto& x : topo["sets"].Arr())
	{
		if (x["group"].Int() != 0 || x["lp"].Int() >= 64) continue;
		int core = x["core"].Int();
		auto it = std::find_if(cells.begin(), cells.end(), [&](const CoreCell& c) { return c.core == core; });
		if (it == cells.end())
		{
			cells.push_back({core, {}});
			it = cells.end() - 1;
		}
		it->lps.push_back(x["lp"].Int());
	}
	std::sort(cells.begin(), cells.end(), [](const CoreCell& a, const CoreCell& b) { return a.core < b.core; });
	int clicked = -1;
	const int perRow = 4;
	float gap = std::round(ui::S(6));
	float w = ui::AvailW();
	float cw = std::floor((w - gap * (perRow - 1)) / perRow);
	float ch = std::round(ui::S(58));
	ImDrawList* dl = ImGui::GetWindowDrawList();
	for (size_t i = 0; i < cells.size(); i += perRow)
	{
		ImRect row = ui::Place(ImVec2(w, ch), ui::Thick(0, 0, 0, gap / ui::Dpi()));
		for (size_t k = i; k < cells.size() && k < i + perRow; k++)
		{
			const CoreCell& c = cells[k];
			ImVec2 a(std::round(row.Min.x + (cw + gap) * (float)(k - i)), row.Min.y);
			ImRect cell(a, a + ImVec2(cw, ch));
			ui::DrawBorder(dl, cell, ui::C("Panel2"), ui::C("Line"), 1, ui::S(ui::RadiusSm));
			ui::LblAt(dl, cell.Min + ui::S(7, 7), "C" + std::to_string(c.core), ui::C("Dim"), 9, 0.1f, ui::Weight::Medium);
			bool irq = false;
			for (int lp : c.lps) irq = irq || ((marks >> lp) & 1) != 0;
			if (irq)
			{
				ImVec2 ts = ui::LblSize("IRQ", 8, 0.1f);
				ui::LblAt(dl, ImVec2(cell.Max.x - ui::S(7) - ts.x, cell.Min.y + ui::S(7.5f)), "IRQ", ui::C("Accent"), 8, 0.1f, ui::Weight::Medium);
			}
			float bx = cell.Min.x + ui::S(6), by = cell.Min.y + ui::S(26), bh = std::round(ui::S(24));
			float inner = cw - ui::S(12), bgap = std::round(ui::S(4));
			int n = (int)c.lps.size();
			float bw = std::floor((inner - bgap * (float)(n - 1)) / (float)n);
			for (int j = 0; j < n; j++)
			{
				int lp = c.lps[(size_t)j];
				ImRect b(ImVec2(std::round(bx + (bw + bgap) * (float)j), by), ImVec2(std::round(bx + (bw + bgap) * (float)j) + bw, by + bh));
				bool on = ((mask >> lp) & 1) != 0, hov = false;
				if (Hit(("##lp" + std::to_string(lp)).c_str(), b, &hov)) clicked = lp;
				if (on) dl->AddRectFilled(b.Min, b.Max, ui::C("Strong"), ui::S(3));
				else ui::DrawBorder(dl, b, hov ? ui::C("Pop") : ui::C("Well"), ui::C(hov ? "Edge" : "Line2"), 1, ui::S(3));
				std::string t = Pad(lp);
				ImVec2 ts = ui::LblSize(t, 10, 0.04f);
				ui::LblAt(dl, ImVec2(std::round(b.GetCenter().x - ts.x / 2), std::round(b.GetCenter().y - ts.y / 2)), t, ui::C(on ? "Ink" : hov ? "Text" : "Dim"), 10, 0.04f, ui::Weight::Medium);
			}
		}
	}
	return clicked;
}

/// The mask a base gives on this processor: all, one thread per core, without the first core, without the cores
/// that carry a device interrupt.
uint64_t BaseMask(const json::Value& topo, const std::string& base, uint64_t irq)
{
	uint64_t full = topo["full_mask"].U64(), m = 0;
	int first = topo["first_core"].Int();
	std::vector<int> seen, irqCores;
	for (const auto& x : topo["sets"].Arr())
		if (x["group"].Int() == 0 && x["lp"].Int() < 64 && ((irq >> x["lp"].Int()) & 1) != 0) irqCores.push_back(x["core"].Int());
	for (const auto& x : topo["sets"].Arr())
	{
		if (x["group"].Int() != 0 || x["lp"].Int() >= 64) continue;
		int lp = x["lp"].Int(), core = x["core"].Int();
		bool take = true;
		if (base == "single")
		{
			take = std::find(seen.begin(), seen.end(), core) == seen.end();
			seen.push_back(core);
		}
		else if (base == "noc0") take = core != first;
		else if (base == "noirq") take = std::find(irqCores.begin(), irqCores.end(), core) == irqCores.end();
		if (take) m |= 1ull << lp;
	}
	return m == 0 ? full : m;
}

bool BlockBtn(const std::string& label, bool primary, bool enabled = true, float top = 8)
{
	ui::ButtonStyle b = ui::BtnStyle(0);
	b.width = -1;
	b.height = 32;
	b.margin = ui::Thick(0, top, 0, 0);
	b.enabled = enabled;
	ui::Primary(b, primary);
	return ui::Button(label, b);
}

} // namespace

void Shell::DrawToolDetail(ImRect r)
{
	ToolsState& s = TS(tools_);
	const Tool* tp = Find(s.sel);
	if (!tp) return;
	const Tool& t = *tp;
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float line = std::max(1.0f, std::round(ui::S(1)));
	// the top row: "04 — Detail" and the close button
	float topH = std::round(ui::S(52));
	ui::LblAt(dl, ImVec2(r.Min.x + ui::S(16), r.Min.y + topH / 2 - ui::FontPx(ui::Face::Mono, 10) / 2), "04 \xE2\x80\x94 " + L::T("Details"), ui::C("Dim"));
	{
		ImRect x(ImVec2(r.Max.x - ui::S(16) - ui::S(24), r.Min.y + topH / 2 - ui::S(12)), ImVec2(r.Max.x - ui::S(16), r.Min.y + topH / 2 + ui::S(12)));
		bool hov = false;
		bool click = Hit("##closedetail", x, &hov);
		if (hov) dl->AddRectFilled(x.Min, x.Max, ui::C("Pop"), ui::S(ui::RadiusSm));
		ImVec2 c = x.GetCenter();
		float k = ui::S(4.5f);
		dl->AddLine(c - ImVec2(k, k), c + ImVec2(k, k), ui::C(hov ? "Strong" : "Dim"), ui::S(1.4f));
		dl->AddLine(c + ImVec2(-k, k), c + ImVec2(k, -k), ui::C(hov ? "Strong" : "Dim"), ui::S(1.4f));
		if (click)
		{
			s.sel = 0;
			return;
		}
	}
	dl->AddRectFilled(ImVec2(r.Min.x, r.Min.y + topH), ImVec2(r.Max.x, r.Min.y + topH + line), ui::C("Line"));
	ImRect in(ImVec2(r.Min.x, r.Min.y + topH + line), r.Max);
	ImGui::SetCursorScreenPos(in.Min);
	ImGui::PushID(t.id);
	ImGui::BeginChild("##detail", in.GetSize(), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
	ImGui::SetCursorPos(ui::S(16, 16));   // window-local: an absolute position here would ignore the scroll
	{
		ui::Box box(in.Min.x + ui::S(16), in.Max.x - ui::S(16));
		ImDrawList* dd = ImGui::GetWindowDrawList();
		ui::TextStyle num;
		num.size = 11;
		num.brush = "Faint";
		num.face = ui::Face::Mono;
		num.margin = ui::Thick(0, 0, 0, 6);
		ui::TextEx(Pad(t.id) + " / " + CatName(t.cat), num);
		ui::TextStyle nm;
		nm.size = 18;
		nm.weight = ui::Weight::Medium;
		nm.brush = "Strong";
		nm.wrap = true;
		ui::TextEx(L::T(t.name), nm);
		{
			// the section tag and the star at the right
			ImRect row = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(24))), ui::Thick(0, 6, 0, 0));
			ui::LblAt(dd, ImVec2(row.Min.x, row.GetCenter().y - ui::FontPx(ui::Face::Mono, 10) / 2), CatName(t.cat), ui::C("Dim"), 10, 0.1f, ui::Weight::Normal);
			ImRect sr(ImVec2(row.Max.x - ui::S(24), row.Min.y), row.Max);
			bool hov = false;
			bool fav = Has(s.fav, t.id);
			if (Hit("##dfav", sr, &hov))
			{
				if (fav) s.fav.erase(std::remove(s.fav.begin(), s.fav.end(), t.id), s.fav.end());
				else s.fav.push_back(t.id);
				core::SetSetting("ToolsFav", JoinIds(s.fav));
			}
			Star(dd, sr.GetCenter(), ui::S(6), fav, ui::C(fav ? "Strong" : hov ? "Text" : "Dim"));
		}
		ui::Text(L::T(t.desc), 13, "Text", false, true, ui::Thick(0, 10, 0, 0));
		auto st = StatusOf(t, s, state_, facts_);
		Sec(L::T("Facts"));
		MetaRow(L::T("Number"), Pad(t.id));
		MetaRow(L::T("Section"), CatName(t.cat));
		MetaRow(L::T("Acts"), t.kind == Kind::Sys && s.d["sys_always"].Bool() ? L::T("Always while on") : L::T(t.scope));
		if (!st.first.empty()) MetaRow(L::T("State"), st.first);

		switch (t.kind)
		{
		case Kind::Game:
		{
			bool on = s.d["game_on"].Bool();
			bool working = on && s.d["state"].Int() == 2;
			Sec(L::T("State"));
			// A click that ends where it began (arming failed, the click was refused, the tray was faster) never changes
			// game_on: the switch comes back after 3 s.
			if (s.clicked && app::Now() - s.clickedAt > 3.0) s.clicked = false;
			bool free = !s.clicked && state_["button_enabled"].Bool(true);
			ImRect row = CtlRow(L::T("Thread optimizer"), 40);
			bool flip = SwitchAt(row, "##gsw", on, free);
			const std::string& why = !s.d["why"].Str().empty() ? s.d["why"].Str() : state_["blocked"].Str();
			if (!why.empty()) ui::Text(why, 12, "Warn", false, true, ui::Thick(0, 4, 0, 0));
			Sec(L::T("Session"));
			double age = state_["applied_age_s"].Num(-1);
			Stats({{L::T("Changed"), std::to_string(working ? s.d["changed"].Int() : 0)}, {L::T("Step"), "2 " + L::T("s")}, {L::T("Running"), working && age >= 0 ? ui::Elapsed(age) : "\xE2\x80\x94"}});
			if (BlockBtn(L::T("Open the thread rules") + "##gorules", false, true, 12)) OpenTool(4);
			if (BlockBtn((on ? L::T("Turn off") : L::T("Turn on")) + "##gbtn", !on, free, 16)) flip = true;
			if (flip)
			{
				s.clicked = true;
				s.clickedWas = on;
				s.clickedAt = app::Now();
				app::WakeIn(3050);
				dos_auto_click();
			}
			break;
		}
		case Kind::Sys:
		{
			bool on = s.d["sys_on"].Bool();
			Sec(L::T("State"));
			ImRect row = CtlRow(L::T("Lower system threads"), 40);
			bool flip = SwitchAt(row, "##ssw", on);
			bool always = s.d["sys_always"].Bool();
			if (!s.whenLoaded)
			{
				s.cWhen = ui::Combo(170, {{"game", L::T("While a game runs")}, {"always", L::T("Always while on")}});
				s.cWhen.height = 30;
				s.cWhen.Select(always ? "always" : "game");
				s.whenLoaded = true;
			}
			row = CtlRow(L::T("When"), 170);
			if (ComboAt(row, s.cWhen, "##swhen"))
			{
				json::Value res = bridge::OptSysMode(s.cWhen.Key() == "always", false);
				s.confirmAlways = res["confirm"].Bool();
				s.confirmSys = false;
				if (!s.confirmAlways) s.whenLoaded = false;
				LoadOpt(s, true);
			}
			if (s.confirmAlways)
			{
				ui::Text(L::T("Lower the background also without a game? The desktop, Explorer and other programs can respond slower until you turn it off."), 12, "Strong", false, true, ui::Thick(0, 10, 0, 0));
				if (BlockBtn(L::T("Yes, always") + "##alwyes", true)) { bridge::OptSysMode(true, true); s.confirmAlways = s.whenLoaded = false; LoadOpt(s, true); }
				if (BlockBtn(L::T("Cancel") + "##alwno", false)) s.confirmAlways = s.whenLoaded = false;
			}
			Sec(L::T("Profile"));
			Stats({{L::T("Programs"), std::to_string(s.d["sys"]["programs"].Int())}, {L::T("Rules"), std::to_string(s.d["sys"]["rules"].Int())}});
			if (always) NoteBox(L::T("Always: works without a game too, for example before a tournament or with a game that is not on the list. Everything goes back when you turn it off or close the Toolbox."));
			NoteBox(L::T("While a game runs, threads of the desktop compositor, Explorer, svchost, text input, Steam, Discord and other programs get lower priorities. The desktop and overlays can respond slower while you play. When the game closes, everything goes back. Logon, security and anti-cheat processes are never touched."));
			if (s.confirmSys)
			{
				ui::Text(L::T("Turn on System threads?"), 13, "Strong", false, true, ui::Thick(0, 14, 0, 0));
				if (BlockBtn(L::T("Yes, turn on") + "##sysyes", true))
				{
					bridge::OptSys(true);
					s.confirmSys = false;
					LoadOpt(s, true);
				}
				if (BlockBtn(L::T("Cancel") + "##sysno", false)) s.confirmSys = false;
			}
			else if (BlockBtn((on ? L::T("Turn off") : L::T("Turn on")) + "##sbtn", !on, true, 16)) flip = true;
			if (flip)
			{
				if (on) bridge::OptSys(false);
				else if (s.d["sys_confirmed"].Bool()) bridge::OptSys(true);
				else s.confirmSys = true;
				LoadOpt(s, true);
			}
			Sec(L::T("Programs of the profile"));
			ui::Text(L::T("Switch one off and it is left alone. Compare with a measurement, one program at a time."), 12, "Text", false, true, ui::Thick(0, 0, 0, 6));
			{
				ImDrawList* pd = ImGui::GetWindowDrawList();
				float hair = std::max(1.0f, std::round(ui::S(1)));
				const auto& items = s.d["sys"]["items"].Arr();
				std::string hitExe;
				bool hitOn = false;
				for (int i = 0; i < (int)items.size(); i++)
				{
					const json::Value& it = items[(size_t)i];
					ImGui::PushID(3000 + i);
					ImRect r = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(42))));
					ImVec2 after = ImGui::GetCursorScreenPos();
					bool on1 = it["on"].Bool();
					int n = it["rules"].Int();
					ui::TextFit(pd, ImVec2(r.Min.x, r.Min.y + ui::S(6)), ui::Face::Ui, ui::Weight::Medium, 12, ui::C(on1 ? "Strong" : "Dim"), it["exe"].Str(), r.GetWidth() - ui::S(46), ImGui::GetID("##sp"));
					ui::LblAt(pd, ImVec2(r.Min.x, r.Min.y + ui::S(25)), n > 0 ? L::F("{0} rules", {std::to_string(n)}) : L::T("Only without the priority boost"), ui::C("Dim"), 9, 0.06f, ui::Weight::Normal, r.GetWidth() - ui::S(46));
					float sx = r.Max.x - ui::S(34);
					ImGui::SetCursorScreenPos(ImVec2(std::round(sx), std::round(r.Min.y + ui::S(5))));
					{
						ui::Box bx(sx, sx + ui::S(34));
						if (Switch("##spsw", on1, true)) { hitExe = it["exe"].Str(); hitOn = !on1; }
					}
					pd->AddRectFilled(ImVec2(r.Min.x, r.Max.y - hair), r.Max, ui::C("Hair"));
					ImGui::SetCursorScreenPos(after);
					ImGui::PopID();
				}
				if (!hitExe.empty())
				{
					bridge::OptSysProgram(hitExe, hitOn);
					LoadOpt(s, true);
				}
			}
			break;
		}
		case Kind::Profile:
		{
			const json::Value p = s.d["profile"];   // a copy: every list and switch below reloads s.d in the middle of the frame
			Sec(L::T("Game"));
			ImRect row = CtlRow(p["own"].Bool() ? L::T("Own profile") : p["factory"].Bool() ? L::T("Factory profile") : L::T("Empty profile"), 150);
			if (ComboAt(row, s.cGame, "##pgame"))
			{
				s.game = s.cGame.Key();
				LoadOpt(s, true);
			}
			Sec(L::T("Process"));
			bool ch = false;
			row = CtlRow(L::T("Process class"), 150);
			ch |= ComboAt(row, s.cCls, "##pcls");
			row = CtlRow(L::T("Disk priority"), 150);
			ch |= ComboAt(row, s.cIo, "##pio");
			row = CtlRow(L::T("Memory priority"), 150);
			ch |= ComboAt(row, s.cMem, "##pmem");
			row = CtlRow(L::T("Power saving"), 150);
			ch |= ComboAt(row, s.cEco, "##peco");
			row = CtlRow(L::T("Priority boost"), 150);
			ch |= ComboAt(row, s.cBoost, "##pboost");
			if (ch) SaveProfile(s);
			if (!s.err.empty()) ui::Text(s.err, 11, "Error", false, true, ui::Thick(0, 8, 0, 0));
			if (!s.findAsked)
			{
				s.findAsked = true;
				s.findJob.Start(bridge::GamesFind());
			}
			{
				json::Value fr;
				if (s.findJob.Poll(fr)) s.findJ = fr;
#ifdef DOS_UI_SHOT
				// screenshots only: sample games, this machine has none
				if (s.findJ["items"].Arr().empty())
					s.findJ = json::Parse(R"J({"items":[{"name":"Counter-Strike 2","exe":"cs2.exe","source":"Steam","protected":"","on":true},{"name":"Deep Rock Galactic","exe":"FSD-Win64-Shipping.exe","source":"Steam","protected":"","on":false},{"name":"The Witcher 3","exe":"witcher3.exe","source":"GOG","protected":"","on":false},{"name":"Forza Horizon 5","exe":"ForzaHorizon5.exe","source":"Xbox","protected":"","on":false},{"name":"VALORANT","exe":"VALORANT-Win64-Shipping.exe","source":"Riot","protected":"x","on":false}]})J");
#endif
			}
			Sec(L::T("Games found on this PC"));
			{
				ImDrawList* pd = ImGui::GetWindowDrawList();
				float hair = std::max(1.0f, std::round(ui::S(1)));
				const auto& items = s.findJ["items"].Arr();
				if (s.findJob.Running()) ui::Text(L::T("Searching…"), 12, "Dim", false, true);
				else if (items.empty()) ui::Text(L::T("No games of Steam, Epic, GOG, EA, Ubisoft, Battle.net, Riot or Xbox were found."), 12, "Dim", false, true);
				std::string hitExe;
				bool hitOn = false;
				for (int i = 0; i < (int)items.size(); i++)
				{
					const json::Value& it = items[(size_t)i];
					ImGui::PushID(2000 + i);
					bool locked = !it["protected"].Str().empty();
					bool listed = false;
					for (const json::Value& g : s.d["games"].Arr()) listed |= _stricmp(g["exe"].Str().c_str(), it["exe"].Str().c_str()) == 0;
					ImRect r = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(50))));
					ImVec2 after = ImGui::GetCursorScreenPos();
					float nameW = r.GetWidth() - ui::S(locked ? 4 : 46);
					ui::TextFit(pd, ImVec2(r.Min.x, r.Min.y + ui::S(9)), ui::Face::Ui, ui::Weight::Medium, 12, ui::C(locked ? "Dim" : "Strong"), it["name"].Str(), nameW, ImGui::GetID("##gn"));
					ui::LblAt(pd, ImVec2(r.Min.x, r.Min.y + ui::S(29)), locked ? L::T("Protected by an anti-cheat, never changed") : it["source"].Str() + " \xC2\xB7 " + it["exe"].Str(), ui::C("Dim"), 9, 0.06f, ui::Weight::Normal, nameW);
					if (!locked)
					{
						float sx = r.Max.x - ui::S(34);
						ImGui::SetCursorScreenPos(ImVec2(std::round(sx), std::round(r.Min.y + ui::S(7))));
						ui::Box bx(sx, sx + ui::S(34));
						if (Switch("##gsel", listed, true)) { hitExe = it["exe"].Str(); hitOn = !listed; }
					}
					pd->AddRectFilled(ImVec2(r.Min.x, r.Max.y - hair), r.Max, ui::C("Hair"));
					ImGui::SetCursorScreenPos(after);
					ImGui::PopID();
				}
				if (!hitExe.empty())
				{
					json::Value res = bridge::GamesSet(hitExe, hitOn);
					s.findErr = res["ok"].Bool() ? "" : res["error"].Str();
					if (res["ok"].Bool()) s.game = hitOn ? hitExe : "";
					LoadOpt(s, true);
				}
				if (!s.findErr.empty()) ui::Text(s.findErr, 11, "Error", false, true, ui::Thick(0, 8, 0, 0));
				NoteBox(L::T("A ticked game starts with an empty profile: its threads are not changed until you set rules. The core tools work for it at once."));
				{
					bool eac = s.d["eac_on"].Bool();
					ImRect er = CtlRow(L::T("Easy Anti-Cheat games"), 40);
					if (SwitchAt(er, "##eacsw", eac))
					{
						if (eac) { bridge::EacSet(false, false); s.confirmEac = false; LoadOpt(s, true); s.findJob.Start(bridge::GamesFind()); }
						else s.confirmEac = true;
					}
					if (s.confirmEac)
					{
						ui::Text(L::T("Allow changes in games under Easy Anti-Cheat?"), 13, "Strong", false, true, ui::Thick(0, 10, 0, 0));
						ui::Text(L::T("Epic did not approve this. The anti-cheat records every program that opens its game and may act on it. Your account can be banned, and Domain OS cannot get it back. Many changes will be refused anyway."), 12, "Strong", false, true, ui::Thick(0, 6, 0, 0));
						if (BlockBtn(L::T("I understand the risk, allow") + "##eacyes", false)) { bridge::EacSet(true, true); s.confirmEac = false; LoadOpt(s, true); s.findJob.Start(bridge::GamesFind()); }
						if (BlockBtn(L::T("Cancel") + "##eacno", true)) s.confirmEac = false;
					}
					else if (!eac) NoteBox(L::T("Off: Fortnite, Apex Legends, Rust, Elden Ring, Fall Guys and The Finals are never changed."));
					else NoteBox(L::T("On: these games can be ticked. Toolbox does not read their memory, opens them once a minute at most and does not repeat a refused change."));
				}
				{
					bool vg = s.d["vanguard_on"].Bool();
					ImRect vr = CtlRow(L::T("VALORANT (Riot Vanguard)"), 40);
					if (SwitchAt(vr, "##vgsw", vg))
					{
						if (vg) { bridge::VanguardSet(false, false); s.confirmVg = false; LoadOpt(s, true); s.findJob.Start(bridge::GamesFind()); }
						else s.confirmVg = true;
					}
					if (s.confirmVg)
					{
						ui::Text(L::T("Allow the mask in VALORANT?"), 13, "Strong", false, true, ui::Thick(0, 10, 0, 0));
						ui::Text(L::T("Riot did not approve this. Vanguard can stop the game, and it can ban your account and this PC, also for new accounts. Domain OS cannot undo a ban."), 12, "Strong", false, true, ui::Thick(0, 6, 0, 0));
						if (BlockBtn(L::T("I understand the risk, allow") + "##vgyes", false)) { bridge::VanguardSet(true, true); s.confirmVg = false; LoadOpt(s, true); s.findJob.Start(bridge::GamesFind()); }
						if (BlockBtn(L::T("Cancel") + "##vgno", true)) s.confirmVg = false;
					}
					else if (!vg) NoteBox(L::T("Off: VALORANT is never changed."));
					else NoteBox(L::T("On: VALORANT can be ticked. It gets the mask only. Toolbox does not read its memory and opens it once a minute at most."));
				}
				if (BlockBtn(L::T("Search again") + "##findagain", false, !s.findJob.Running())) s.findJob.Start(bridge::GamesFind());
			}
			Sec(L::T("Games"));
			if (s.addOpen)
			{
				ui::Text(L::T("The program's file name, like game.exe"), 11, "Dim", false, true, ui::Thick(0, 0, 0, 6));
				ui::Input("##addname", s.addName, ui::AvailW() / ui::Dpi(), ui::Thick(0), 80);
				if (!s.addErr.empty()) ui::Text(s.addErr, 11, "Error", false, true, ui::Thick(0, 6, 0, 0));
				if (BlockBtn(L::T("Add") + "##addok", true))
				{
					json::Value res = bridge::OptGameAdd(s.addName);
					if (res["ok"].Bool())
					{
						s.game = res["exe"].Str();
						s.addOpen = false;
						LoadOpt(s, true);
					}
					else s.addErr = res["error"].Str();
				}
				if (BlockBtn(L::T("Cancel") + "##addno", false)) s.addOpen = false;
			}
			else
			{
				if (BlockBtn(L::T("Add a game") + "##addgame", false, true, 0))
				{
					s.addOpen = true;
					s.addName.clear();
					s.addErr.clear();
				}
				if (s.d["games"].Arr().size() > 1)
				{
					ui::ButtonStyle b = ui::BtnStyle(0);
					b.width = -1;
					b.height = 32;
					b.margin = ui::Thick(0, 8, 0, 0);
					if (ui::ConfirmBtn("rmgame", L::F("Remove {0}", {s.game}), b))
					{
						bridge::OptGameRemove(s.game);
						s.game.clear();
						LoadOpt(s, true);
					}
				}
				if (p["own"].Bool())
				{
					ui::ButtonStyle b = ui::BtnStyle(0);
					b.width = -1;
					b.height = 32;
					b.margin = ui::Thick(0, 8, 0, 0);
					if (ui::ConfirmBtn("resetprofile", L::T("Reset to the factory profile"), b))
					{
						bridge::OptProfileReset(s.game);
						LoadOpt(s, true);
					}
				}
			}
			break;
		}
		case Kind::Rules:
			DrawRules();
			break;
		case Kind::Mask:
		case Kind::Aff:
		{
			bool aff = t.kind == Kind::Aff;
			ToolsState::CoreDraft& c = s.core[aff ? 1 : 0];
			if (s.topoJ.IsNull()) s.topoJ = bridge::Topo();
			if (!c.loaded)
			{
				s.coresJ = bridge::Cores();
				c.on = s.coresJ[aff ? "aff_on" : "sets_on"].Bool();
				c.applied = c.mask = s.coresJ[aff ? "aff_mask" : "sets_mask"].U64();
				c.basis = ui::Combo(288, {{"all", L::T("All cores")}, {"single", L::T("One thread per core")}, {"noc0", L::T("Without core 0")}, {"noirq", L::T("Without cores with interrupts")}});
				c.basis.height = 30;
				c.basis.Select("all");
				c.err.clear();
				c.loaded = true;
			}
			uint64_t full = s.topoJ["full_mask"].U64(), irq = s.coresJ["irq"].U64();
			int logical = s.topoJ["logical"].Int();
			auto store = [&](bool on, uint64_t mask) {
				json::Value res = bridge::CoresSet(aff ? "aff" : "sets", on, mask);
				if (res["ok"].Bool()) c.loaded = false;
				else c.err = res["error"].Str();
			};
			Sec(L::T("State"));
			ImRect row = CtlRow(aff ? L::T("Keep the game on these cores") : L::T("Prefer these cores for the game"), 40);
			if (SwitchAt(row, "##coresw", c.on)) store(!c.on, c.applied);
			Sec(L::T("Base"));
			ui::Text(L::T("Which cores to start from"), 12, "Text", false, true, ui::Thick(0, 0, 0, 8));
			if (c.basis.Draw("##corebase")) c.mask = BaseMask(s.topoJ, c.basis.Key(), irq);
			Sec(L::T("Processor") + " \xC2\xB7 " + std::to_string(s.topoJ["physical"].Int()) + "C / " + std::to_string(logical) + "T");
			int hit = CoreGrid(s.topoJ, c.mask, irq);
			if (hit >= 0) c.mask ^= 1ull << hit;
			Readout(L::T("Mask") + " " + Hex(c.mask), L::T("Applied") + " " + (c.on ? Hex(c.applied) : std::string("\xE2\x80\x94")));
			// the two core tools act only while Game threads is on
			if (c.on && s.states["cores"]["waits"].Bool()) ui::Text(L::T("Waits for Game threads"), 12, "Warn", false, true, ui::Thick(0, 0, 0, 8));
			int cnt = 0;
			for (int i = 0; i < 64; i++) cnt += (int)((c.mask >> i) & 1);
			int left = logical - cnt;
			bool some = cnt > 0;
			Cons(some, L::T("The game has at least one thread"));
			Cons(cnt == logical || left >= 2, L::F("Windows keeps {0} threads to itself", {std::to_string(left)}));
			NoteBox(aff ? L::T("Hard affinity: the game cannot run on other cores. Set when the game starts and every 2 seconds, put back when the game closes. Off by default.")
			            : L::T("Processor sets: Windows prefers these cores for the game, the game and its anti-cheat can still use others. Set when the game starts and every 2 seconds, put back when the game closes. Off by default."));
			const std::string& extra = s.coresJ[aff ? "aff_note" : "sets_note"].Str();
			if (!extra.empty()) NoteBox(extra);
			if (!c.err.empty()) ui::Text(c.err, 11, "Error", false, true, ui::Thick(0, 8, 0, 0));
			if (BlockBtn((aff ? L::T("Apply the affinity") : L::T("Apply the mask")) + "##coreapply", true, some && (c.mask != c.applied || !c.on), 16)) store(true, c.mask);
			if (BlockBtn(L::T("Reset") + "##corereset", false, c.mask != full))
			{
				c.mask = full;
				c.basis.Select("all");
			}
			break;
		}
		case Kind::Irq:
		{
			if (s.topoJ.IsNull()) s.topoJ = bridge::Topo();
			json::Value jr;
			if (!s.irqAsked)
			{
				s.irqAsked = true;
				s.irqList.Start(bridge::DevicesList());
			}
			if (s.irqList.Poll(jr))
			{
#ifdef DOS_UI_SHOT
				// screenshots only: this machine has no devices to show, so the layout is drawn with three sample rows
				jr = json::Parse(R"({"rows":[{"name":"NVIDIA GeForce RTX 5060","msi":true,"storage":false,"pinned":"14"},{"name":"USB xHCI Compliant Host Controller","msi":true,"storage":false,"pinned":""},{"name":"Realtek Gaming 2.5GbE Family Controller","msi":true,"storage":false,"pinned":""},{"name":"Standard NVM Express Controller","msi":true,"storage":true,"pinned":""}]})");
#endif
				s.irqJ = jr;
				// "Core N (first processor of the core)" as in the reference
				std::vector<ui::Opt> opts;
				opts.emplace_back("", L::T("Do not change"));
				std::vector<int> seen;
				for (const auto& x : s.topoJ["sets"].Arr())
				{
					int core = x["core"].Int();
					if (x["group"].Int() != 0 || x["lp"].Int() >= 64 || std::find(seen.begin(), seen.end(), core) != seen.end()) continue;
					seen.push_back(core);
					opts.emplace_back(std::to_string(x["lp"].Int()), L::F("Core {0} ({1})", {std::to_string(core), std::to_string(x["lp"].Int())}));
				}
				size_t n = jr["rows"].Arr().size();
				s.irqSel.assign(n, ui::Combo(150, opts));
				for (auto& c : s.irqSel)
				{
					c.height = 26;
					c.Select("");
				}
				s.irqRes.assign(n, "");
			}
#ifdef DOS_UI_SHOT
			if (s.irqRes.size() > 1 && s.irqRes[0].empty())
			{
				s.irqRes[0] = L::F("{0}% on {1}", {"97", "14"});
				s.irqSel[0].Select("6");
			}
#endif
			if (s.irqCheck.Poll(jr))
			{
				if (s.irqChecking >= 0 && (size_t)s.irqChecking < s.irqRes.size()) s.irqRes[(size_t)s.irqChecking] = jr["ok"].Bool() ? jr["text"].Str() : jr["error"].Str();
				s.irqChecking = -1;
			}
			if (s.irqWrite.Poll(jr))
			{
				// null: the job itself failed (the error is in the journal). Put all back answers without "written".
				if (!jr.IsObj() || !jr["ok"].Bool(true)) s.irqNote = jr["error"].Str().empty() ? L::T("Not finished because of an error, see the Action journal.") : jr["error"].Str();
				else if (jr.Has("written")) s.irqNote = L::F("Written: {0}. Skipped: {1}.", {std::to_string(jr["written"].Int()), std::to_string(jr["skipped"].Int())});
				else s.irqNote = L::T("Everything is put back. Restart Windows.");
				s.irqAsked = false;
				s.core[0].loaded = s.core[1].loaded = s.progLoaded = false;   // their grids mark the pinned processors
			}
			ImDrawList* pd = ImGui::GetWindowDrawList();
			float hair = std::max(1.0f, std::round(ui::S(1)));
			Sec(L::T("Devices"));
			const auto& rows = s.irqJ["rows"].Arr();
			if (s.irqList.Running() || (rows.empty() && s.irqJ.IsNull())) ui::Text(L::T("Reading devices…"), 12, "Dim", false, true);
			// the pin of the graphics card is gone (a driver update): only named, the user writes it again or not
			if (!s.irqJ["warn"].Str().empty()) ui::Text(s.irqJ["warn"].Str(), 12, "Warn", false, true, ui::Thick(0, 0, 0, 8));
			int locked = 0, chosen = 0;
			std::string items;
			for (int i = 0; i < (int)rows.size() && (size_t)i < s.irqSel.size(); i++)
			{
				const json::Value& d = rows[(size_t)i];
				if (d["storage"].Bool() || !d["msi"].Bool())
				{
					locked++;
					continue;
				}
				ImGui::PushID(i);
				float w = ui::AvailW();
				ImRect top = ui::Place(ImVec2(w, std::round(ui::S(26))), ui::Thick(0, 6, 0, 0));
				std::string now = L::T("Now") + " " + (d["pinned"].Str().empty() ? L::T("any") : d["pinned"].Str());
				ImVec2 ns = ui::LblSize(now, 9, 0.08f);
				ui::TextFit(pd, ImVec2(top.Min.x, top.GetCenter().y - ui::FontPx(ui::Face::Ui, 12) / 2), ui::Face::Ui, ui::Weight::Medium, 12, ui::C("Strong"), d["name"].Str(), w - ns.x - ui::S(12), ImGui::GetID("##dn"));
				ui::LblAt(pd, ImVec2(top.Max.x - ns.x, top.GetCenter().y - ns.y / 2), now, ui::C("Dim"), 9, 0.08f, ui::Weight::Normal);
				ImRect ctl = ui::Place(ImVec2(w, std::round(ui::S(28))));
				ImVec2 after = ImGui::GetCursorScreenPos();
				ImGui::SetCursorScreenPos(ImVec2(ctl.Min.x, ctl.Min.y + ui::S(1)));
				{
					ui::Box bx(ctl.Min.x, ctl.Min.x + ui::S(150));
					s.irqSel[(size_t)i].Draw("##dsel");
				}
				bool checking = s.irqChecking == i;
				ImGui::SetCursorScreenPos(ImVec2(ctl.Max.x - ui::S(122), ctl.Min.y + ui::S(1)));
				{
					ui::Box bx(ctl.Max.x - ui::S(122), ctl.Max.x);
					ui::ButtonStyle b = ui::BtnStyle(0);
					b.width = 122;
					b.height = 26;
					b.fontSize = 11;
					b.margin = ui::Thick(0);
					b.enabled = s.irqChecking < 0 && !s.irqWrite.Running();
					if (ui::Button((checking ? L::T("Measuring") + "\xE2\x80\xA6" : L::T("Check 5 s")) + "##dchk", b))
					{
						s.irqChecking = i;
						s.irqRes[(size_t)i].clear();
						s.irqCheck.Start(bridge::IrqCheck(i));
					}
				}
				ImGui::SetCursorScreenPos(after);
				ImRect res = ui::Place(ImVec2(w, std::round(ui::S(24))));
				const std::string& rt = s.irqRes[(size_t)i];
				std::string line = checking ? L::T("Measuring the load") + "\xE2\x80\xA6" : rt.empty() ? L::T("Not checked") : L::T("Check result") + " \xC2\xB7 " + rt;
				ui::LblAt(pd, ImVec2(res.Min.x, res.Min.y + ui::S(5)), line, ui::C(!rt.empty() && !checking ? "Strong" : "Dim"), 9, 0.08f, ui::Weight::Normal, w);
				pd->AddRectFilled(ImVec2(res.Min.x, res.Max.y - hair), res.Max, ui::C("Hair"));
				const std::string& key = s.irqSel[(size_t)i].Key();
				if (!key.empty())
				{
					chosen++;
					items += (items.empty() ? "" : ",") + std::string("{\"index\":") + std::to_string(i) + ",\"lp\":" + key + "}";
				}
				ImGui::PopID();
			}
			if (locked > 0) ui::Text(L::F("{0} devices are not shown: storage controllers and devices without MSI are never changed.", {std::to_string(locked)}), 11, "Dim", false, true, ui::Thick(0, 10, 0, 0));
			NoteBox(L::T("The check only measures for 5 seconds on which processors the device's driver worked; it changes nothing. Writing saves the current values first, then restarts the device. Put all back restarts the devices too. Not while a game runs."));
			if (!s.irqNote.empty()) ui::Text(s.irqNote, 12, "Text", false, true, ui::Thick(0, 10, 0, 0));
			bool busy = s.irqWrite.Running() || s.irqChecking >= 0 || s.irqList.Running();
			{
				ui::ButtonStyle b = ui::BtnStyle(0);
				b.width = -1;
				b.height = 32;
				b.margin = ui::Thick(0, 16, 0, 0);
				b.enabled = chosen > 0 && !busy;
				ui::Primary(b, true);
				if (ui::ConfirmBtn("irqwrite", L::T("Write"), b, items)) s.irqWrite.Start(bridge::IrqWriteAll("[" + items + "]"));
				ui::ButtonStyle r = ui::BtnStyle(0);
				r.width = -1;
				r.height = 32;
				r.margin = ui::Thick(0, 8, 0, 0);
				r.enabled = !busy;
				if (ui::ConfirmBtn("irqback", L::T("Put all back"), r)) s.irqWrite.Start(bridge::DevicesRestore("layout"));
			}
			break;
		}
		case Kind::Journal:
		{
			double now = app::Now();
			if (now - s.jourAt > 1.0)
			{
				s.jourJ = bridge::Journal();
				s.jourAt = now;
			}
			ImDrawList* pd = ImGui::GetWindowDrawList();
			float hair = std::max(1.0f, std::round(ui::S(1)));
			if (BlockBtn(L::T("Open the log folder") + "##jopen", false, true, 16)) bridge::OpenLog();
			Sec(L::T("Last actions") + "  \xC2\xB7  " + L::T("newest first"));
			const auto& items = s.jourJ["items"].Arr();
			if (items.empty()) ui::Text(L::T("Nothing yet."), 12, "Dim", false, true);
			for (const json::Value& e : items)
			{
				ImVec2 p = ImGui::GetCursorScreenPos();
				ui::LblAt(pd, ImVec2(p.x, p.y + ui::S(7)), e["time"].Str(), ui::C(e["error"].Bool() ? "Error" : e["warn"].Bool() ? "Warn" : "Faint"), 9, 0.04f, ui::Weight::Normal);
				ui::Text(e["text"].Str(), 11.5f, e["error"].Bool() ? "Error" : e["warn"].Bool() ? "Warn" : "Text", false, true, ui::Thick(62, 5, 0, 6));
				ImRect hl = ui::Place(ImVec2(ui::AvailW(), hair));
				pd->AddRectFilled(hl.Min, hl.Max, ui::C("Hair"));
			}
			break;
		}
		case Kind::Snapshots:
		{
			if (!s.snapLoaded)
			{
				s.snapJ = bridge::Snapshots();
				s.snapLoaded = true;
#ifdef DOS_UI_SHOT
				// screenshots only: sample rows
				if (s.snapJ["items"].Arr().empty())
					s.snapJ = json::Parse(R"J({"items":[{"name":"Турнир","when":"2026-12-02","games":1,"programs":2},{"name":"Каждый день","when":"2026-11-30","games":2,"programs":0}],"files":["Toolbox-settings-Турнир.json"]})J");
#endif
			}
			ImDrawList* pd = ImGui::GetWindowDrawList();
			float hair = std::max(1.0f, std::round(ui::S(1)));
			auto act = [&](const char* what, const std::string& name, const std::string& file = "") {
				json::Value res = bridge::SnapshotDo(what, name, file);
				s.snapErr = !res["ok"].Bool();
				s.snapNote = s.snapErr ? res["error"].Str() : res["text"].Str();
				s.snapLoaded = false;
				if (!s.snapErr && std::string(what) == "snapshot_apply") SettingsReplaced(s);
			};
			Sec(L::T("Saved profiles"));
			const auto& items = s.snapJ["items"].Arr();
			if (items.empty()) ui::Text(L::T("No profiles yet."), 12, "Dim", false, true);
			for (int i = 0; i < (int)items.size(); i++)
			{
				const json::Value& it = items[(size_t)i];
				ImGui::PushID(i);
				std::string nm = it["name"].Str();
				ImRect r = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(46))), ui::Thick(0, 4, 0, 0));
				ui::TextFit(pd, ImVec2(r.Min.x, r.Min.y + ui::S(6)), ui::Face::Ui, ui::Weight::Medium, 12, ui::C("Strong"), nm, r.GetWidth(), ImGui::GetID("##pn"));
				ui::LblAt(pd, ImVec2(r.Min.x, r.Min.y + ui::S(26)), it["when"].Str() + " \xC2\xB7 " + L::F("games {0}, programs {1}", {std::to_string(it["games"].Int()), std::to_string(it["programs"].Int())}), ui::C("Dim"), 9, 0.06f, ui::Weight::Normal, r.GetWidth());
				{
					ui::Row row(ui::Thick(0));
					ui::ButtonStyle b = ui::BtnStyle(0);
					b.height = 26;
					b.fontSize = 11;
					b.padding = ui::Thick(9, 0);
					b.margin = ui::Thick(0, 0, 6, 0);
					ui::ButtonStyle pb = b;
					ui::Primary(pb, true);
					if (ui::ConfirmBtn("papply", L::T("Apply"), pb, nm)) act("snapshot_apply", nm);
					if (ui::Button(L::T("To a file") + "##pexp", b)) act("snapshot_export", nm);
					if (ui::ConfirmBtn("pdel", L::T("Delete"), b, nm)) act("snapshot_delete", nm);
				}
				ImRect hl = ui::Place(ImVec2(ui::AvailW(), hair), ui::Thick(0, 10, 0, 0));
				pd->AddRectFilled(hl.Min, hl.Max, ui::C("Hair"));
				ImGui::PopID();
			}
			Sec(L::T("New profile"));
			ui::Text(L::T("Saves the settings of Toolbox as they are now."), 11.5f, "Dim", false, true, ui::Thick(0, 0, 0, 8));
			ui::Input("##snapname", s.snapName, ui::AvailW() / ui::Dpi(), ui::Thick(0), 60);
			if (BlockBtn(L::T("Save a profile") + "##snapsave", true, !s.snapName.empty()))
			{
				act("snapshot_save", s.snapName);
				if (!s.snapErr) s.snapName.clear();
			}
			const auto& files = s.snapJ["files"].Arr();
			Sec(L::T("From a file"));
			if (files.empty()) ui::Text(L::T("Put a profile file into Downloads and open this tool again."), 11.5f, "Dim", false, true);
			for (int i = 0; i < (int)files.size(); i++)
			{
				ImGui::PushID(500 + i);
				if (BlockBtn(files[(size_t)i].Str() + "##file", false, true, i ? 6.0f : 0.0f)) act("snapshot_import", "", files[(size_t)i].Str());
				ImGui::PopID();
			}
			if (!s.snapNote.empty()) ui::Text(s.snapNote, 11.5f, s.snapErr ? "Error" : "Text", false, true, ui::Thick(0, 10, 0, 0));
			NoteBox(L::T("A profile holds only the settings of Toolbox: the games with their profiles and rules, the game mask and affinity, the programs with their cores and the favourites. Nothing of Windows is in it. A profile is not applied while a game runs."));
			break;
		}
		case Kind::Startup:
		{
			if (!s.startLoaded)
			{
				s.startJ = bridge::Startup();
				s.startLoaded = true;
#ifdef DOS_UI_SHOT
				// screenshots only: sample rows, this machine starts nothing at logon
				if (s.startJ["items"].Arr().empty())
					s.startJ = json::Parse(R"J({"items":[{"id":"a","name":"Steam","exe":"steam.exe","place":"этот пользователь","on":true,"locked":""},{"id":"b","name":"Discord","exe":"Discord.exe","place":"этот пользователь","on":false,"locked":""},{"id":"c","name":"SecurityHealth","exe":"SecurityHealthSystray.exe","place":"все пользователи","on":true,"locked":"Часть Windows или её защиты: не меняется"}],"removed":[{"id":"d","name":"OneDrive","exe":"OneDrive.exe"}]})J");
#endif
			}
			ImDrawList* pd = ImGui::GetWindowDrawList();
			float hair = std::max(1.0f, std::round(ui::S(1)));
			auto act = [&](const char* what, const std::string& id, bool on) {
				json::Value res = bridge::StartupDo(what, id, on);
				s.startErr = res["ok"].Bool() ? "" : res["error"].Str();
				s.startLoaded = false;
			};
			Sec(L::T("Programs at logon"));
			const auto& items = s.startJ["items"].Arr();
			if (items.empty()) ui::Text(L::T("Nothing starts from the Run keys."), 12, "Dim", false, true);
			for (int i = 0; i < (int)items.size(); i++)
			{
				const json::Value& it = items[(size_t)i];
				ImGui::PushID(i);
				bool locked = !it["locked"].Str().empty();
				ImRect r = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(50))));
				ImVec2 after = ImGui::GetCursorScreenPos();
				float nameW = r.GetWidth() - ui::S(locked ? 46 : 78);
				ui::TextFit(pd, ImVec2(r.Min.x, r.Min.y + ui::S(9)), ui::Face::Ui, ui::Weight::Medium, 12, ui::C(locked ? "Text" : "Strong"), it["name"].Str(), nameW, ImGui::GetID("##sn"));
				ui::LblAt(pd, ImVec2(r.Min.x, r.Min.y + ui::S(29)), locked ? it["locked"].Str() : it["exe"].Str() + " \xC2\xB7 " + it["place"].Str(), ui::C("Dim"), 9, 0.06f, ui::Weight::Normal, r.GetWidth() - ui::S(46));
				float sx = r.Max.x - ui::S(34) - (locked ? 0 : ui::S(32));
				ImGui::SetCursorScreenPos(ImVec2(std::round(sx), std::round(r.Min.y + ui::S(7))));
				{
					ui::Box bx(sx, sx + ui::S(34));
					if (Switch("##ssw", it["on"].Bool(), !locked)) act("startup_set", it["id"].Str(), !it["on"].Bool());
				}
				if (!locked)
				{
					ImRect dr(ImVec2(r.Max.x - ui::S(24), r.Min.y + ui::S(5)), ImVec2(r.Max.x, r.Min.y + ui::S(29)));
					if (BinIcon(dr, it["id"].Str())) act("startup_remove", it["id"].Str(), false);
				}
				pd->AddRectFilled(ImVec2(r.Min.x, r.Max.y - hair), r.Max, ui::C("Hair"));
				ImGui::SetCursorScreenPos(after);
				ImGui::PopID();
			}
			if (!s.startErr.empty()) ui::Text(s.startErr, 11, "Error", false, true, ui::Thick(0, 8, 0, 0));
			const auto& gone = s.startJ["removed"].Arr();
			if (!gone.empty())
			{
				Sec(L::T("Deleted here"));
				for (int i = 0; i < (int)gone.size(); i++)
				{
					const json::Value& it = gone[(size_t)i];
					ImGui::PushID(1000 + i);
					ImRect r = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(40))));
					ImVec2 after = ImGui::GetCursorScreenPos();
					ui::TextFit(pd, ImVec2(r.Min.x, r.GetCenter().y - ui::FontPx(ui::Face::Ui, 12) / 2), ui::Face::Ui, ui::Weight::Normal, 12, ui::C("Text"), it["name"].Str(), r.GetWidth() - ui::S(112), ImGui::GetID("##gn"));
					ImGui::SetCursorScreenPos(ImVec2(r.Max.x - ui::S(100), r.Min.y + ui::S(7)));
					{
						ui::Box bx(r.Max.x - ui::S(100), r.Max.x);
						ui::ButtonStyle b = ui::BtnStyle(0);
						b.width = 100;
						b.height = 26;
						b.fontSize = 11;
						b.margin = ui::Thick(0);
						if (ui::Button(L::T("Bring back") + "##sback", b)) act("startup_restore", it["id"].Str(), false);
					}
					pd->AddRectFilled(ImVec2(r.Min.x, r.Max.y - hair), r.Max, ui::C("Hair"));
					ImGui::SetCursorScreenPos(after);
					ImGui::PopID();
				}
			}
			NoteBox(L::T("The switch works like the one in Task Manager: the entry stays, Windows just does not start it. A deleted entry is kept here and can be put back as it was. Entries of Windows, security, anti-cheats and of Toolbox itself are never changed."));
			break;
		}
		case Kind::Reserve:
		{
			{
				json::Value jr;
				if (s.resJob.Poll(jr))
				{
					s.resNote = jr["ok"].Bool() ? L::T("Done. It works after a restart of Windows.") : jr["error"].Str();
					s.resLoaded = false;
				}
			}
			if (!s.resLoaded)
			{
				s.resJ = bridge::Reserve();
				s.resLoaded = true;
			}
			const json::Value& rj = s.resJ;
			Sec(L::T("Checks"));
			for (const auto& c : rj["checks"].Arr()) Cons(c["ok"].Bool(), c["text"].Str());
			Sec(L::T("Now"));
			bool set = !rj["now"].Str().empty();
			Readout(L::T("Reserved") + " " + (set ? rj["now_mask"].Str() : std::string("\xE2\x80\x94")), set ? (rj["pending"].Bool() ? L::T("after a restart") : L::T("Works")) : L::T("Off"));
			if (!rj["target"].Str().empty()) MetaRow(L::T("Would be reserved"), rj["target"].Str());
			NoteBox(L::T("Windows keeps ordinary programs off the reserved cores. Only the cores outside the game half of a processor with a checked split can be reserved (two-die X3D, Intel hybrid). The old value is saved first; a restart of Windows is needed. While it is on, devices without a pin of their own move their interrupts onto the game cores. Not while a game runs."));
			if (!s.resNote.empty()) ui::Text(s.resNote, 12, "Text", false, true, ui::Thick(0, 10, 0, 0));
			bool busy = s.resJob.Running();
			{
				ui::ButtonStyle b = ui::BtnStyle(0);
				b.width = -1;
				b.height = 32;
				b.margin = ui::Thick(0, 16, 0, 0);
				b.enabled = rj["can_apply"].Bool() && !busy;
				ui::Primary(b, true);
				if (ui::ConfirmBtn("reswrite", L::T("Write and check"), b)) s.resJob.Start(bridge::ReservationApply());
				if (rj["can_revert"].Bool())
				{
					ui::ButtonStyle r = ui::BtnStyle(0);
					r.width = -1;
					r.height = 32;
					r.margin = ui::Thick(0, 8, 0, 0);
					r.enabled = !busy;
					if (ui::ConfirmBtn("resremove", L::T("Remove the reserve"), r)) s.resJob.Start(bridge::ReservationRevert());
				}
			}
			break;
		}
		case Kind::Programs:
		{
			if (s.topoJ.IsNull()) s.topoJ = bridge::Topo();
			if (!s.progLoaded)
			{
				s.progJ = bridge::ProgramRules();
				s.coresJ = bridge::Cores();
				s.progLoaded = true;
			}
			ImDrawList* pd = ImGui::GetWindowDrawList();
			float hair = std::max(1.0f, std::round(ui::S(1)));
			const auto& items = s.progJ["items"].Arr();
			if (s.progEdit == -2)
			{
				Sec(L::T("Own cores") + "  \xC2\xB7  " + L::T("while a game runs"));
				int del = -1, edit = -1;
				for (int i = 0; i < (int)items.size(); i++)
				{
					const json::Value& it = items[(size_t)i];
					ImGui::PushID(i);
					ImRect r = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(50))));
					ImVec2 after = ImGui::GetCursorScreenPos();
					float nameW = r.GetWidth() - ui::S(64);
					ui::TextFit(pd, ImVec2(r.Min.x, r.Min.y + ui::S(9)), ui::Face::Ui, ui::Weight::Medium, 12, ui::C("Strong"), it["exe"].Str(), nameW, ImGui::GetID("##pn"));
					int run = it["running"].Int();
					std::string sub = it["cores"].Str() + "  \xC2\xB7  " + (run == 0 ? L::T("not running") : run == 1 ? L::T("running") : L::F("running, {0} processes", {std::to_string(run)}));
					ui::LblAt(pd, ImVec2(r.Min.x, r.Min.y + ui::S(29)), sub, ui::C("Dim"), 9, 0.06f, ui::Weight::Normal, nameW);
					int k = RowIcons(r, 13, it["exe"].Str());
					if (k == 1) edit = i;
					if (k == 2) del = i;
					pd->AddRectFilled(ImVec2(r.Min.x, r.Max.y - hair), r.Max, ui::C("Hair"));
					ImGui::SetCursorScreenPos(after);
					ImGui::PopID();
				}
				if (items.empty()) ui::Text(L::T("No programs yet: nothing is changed."), 12, "Dim", false, true);
				NoteBox(L::T("A program of this list is kept on its cores only while a game runs. When the game closes, or the program is taken off the list, its cores go back. Windows, security and anti-cheat processes cannot be added."));
				if (BlockBtn(L::T("Add a program") + "##progadd", true, true, 16))
				{
					s.progEdit = -1;
					s.progName.clear();
					s.progErr.clear();
					s.progMask = 0;
				}
				if (edit >= 0)
				{
					s.progEdit = edit;
					s.progName = items[(size_t)edit]["exe"].Str();
					s.progMask = items[(size_t)edit]["mask"].U64();
					s.progErr.clear();
				}
				if (del >= 0)
				{
					bridge::ProgramRuleRemove(items[(size_t)del]["exe"].Str());
					s.progLoaded = false;
				}
			}
			else
			{
				Sec(s.progEdit == -1 ? L::T("New program") : s.progName);
				if (s.progEdit == -1)
				{
					ui::Text(L::T("The program's file name, like game.exe"), 11, "Dim", false, true, ui::Thick(0, 0, 0, 6));
					ui::Input("##progname", s.progName, ui::AvailW() / ui::Dpi(), ui::Thick(0, 0, 0, 12), 80);
				}
				ui::Text(L::T("Cores of this program"), 12, "Text", false, true, ui::Thick(0, 0, 0, 8));
				int hit = CoreGrid(s.topoJ, s.progMask, s.coresJ["irq"].U64());
				if (hit >= 0) s.progMask ^= 1ull << hit;
				Readout(L::T("Mask") + " " + Hex(s.progMask), bridge::Ranges(s.progMask));
				if (!s.progErr.empty()) ui::Text(s.progErr, 11, "Error", false, true, ui::Thick(0, 8, 0, 0));
				if (BlockBtn(L::T("Save") + "##progsave", true, s.progMask != 0 && !s.progName.empty(), 12))
				{
					json::Value res = bridge::ProgramRuleSet(s.progName, s.progMask);
					if (res["ok"].Bool())
					{
						s.progEdit = -2;
						s.progLoaded = false;
					}
					else s.progErr = res["error"].Str();
				}
				if (BlockBtn(L::T("Cancel") + "##progno", false)) s.progEdit = -2;
			}
			break;
		}
		case Kind::Topo:
		{
			if (s.topoJ.IsNull()) s.topoJ = bridge::Topo();
			const json::Value& tp = s.topoJ;
			Sec(L::T("Processor"));
			Stats({{L::T("Cores"), std::to_string(tp["physical"].Int())}, {L::T("Threads"), std::to_string(tp["logical"].Int())}});
			ui::Text(facts_["cpu"].Str(), 12, "Text", false, true, ui::Thick(0, 12, 0, 0));
			break;
		}
		case Kind::Clean:
		{
			double bytes = CleanBytes(s, t.key);
			std::string where;
			for (auto& p : s.cleanWhere)
				if (p.first == t.key) where = p.second;
			Sec(L::T("Now"));
			Stats({{L::T("Can be freed"), bytes < 0 ? "\xE2\x80\xA6" : ui::Size((int64_t)bytes)}});
			bool game = GameOn(s, state_);
			if (game && bytes < 0) ui::Text(L::T("A game runs: nothing is counted or cleaned until it closes."), 12, "Text", false, true, ui::Thick(0, 10, 0, 0));
			if (!where.empty())
			{
				ui::TextStyle w;
				w.size = 11;
				w.brush = "Dim";
				w.face = ui::Face::Mono;
				w.wrap = true;
				w.margin = ui::Thick(0, 10, 0, 0);
				ui::TextEx(where, w);
			}
			NoteBox(L::T("Only by this button and never while a game runs. Files a running program holds are left; fresh files are not touched. Nothing is scheduled for a restart."));
			bool busy = s.cleanJob.Running() || s.scanJob.Running() || game;
			bool go = false;
			if (std::string(t.key) == "bin" && !s.cleanJob.Running())
			{
				// the only kind that holds things people fetch back, and Windows cannot bring them back
				ui::ButtonStyle b = ui::BtnStyle(0);
				b.width = -1;
				b.height = 32;
				b.margin = ui::Thick(0, 16, 0, 0);
				b.enabled = !busy && bytes > 0;
				ui::Primary(b, true);
				go = ui::ConfirmBtn("cleanbin", L::F("Delete {0} for good", {ui::Size((int64_t)std::max(0.0, bytes))}), b);
			}
			else go = BlockBtn((s.cleanJob.Running() && s.cleanKey == t.key ? L::T("Cleaning") + "\xE2\x80\xA6" : L::T("Clean")) + "##clean", true, !busy && bytes > 0, 16);
			if (go)
			{
				s.cleanKey = t.key;
				s.cleanNote.clear();
				s.cleanJob.Start(bridge::Start("clean_run", bridge::Args().Add("id", std::string(t.key))));
			}
			if (BlockBtn(L::T("Count again") + "##rescan", false, !busy)) StartScan(s);
			if (!s.cleanNote.empty() && s.cleanKey == t.key) ui::Text(s.cleanNote, 12, "Text", false, true, ui::Thick(0, 10, 0, 0));
			break;
		}
		case Kind::Rollback:
		{
			Sec(L::T("Now"));
			Stats({{L::T("Programs changed"), std::to_string(state_["changed_count"].Int())}, {L::T("Lowered"), std::to_string(state_["background_count"].Int())}});
			NoteBox(L::T("Puts back everything Toolbox changed in running programs and switches Game threads off. The undervolt goes back to stock, and the permissions for Easy Anti-Cheat games and VALORANT are switched off. Settings of Windows the program wrote are returned by the factory reset in Settings."));
			if (BlockBtn(L::T("Put everything back") + "##undo", true, true, 16))
			{
				dos_undo_everything();
				LoadOpt(s, true);
			}
			break;
		}
		case Kind::NvDriver:
			NoteBox(L::T("Reads and writes the driver's profiles the way NVIDIA Profile Inspector does. Before the first change of a setting its original value is saved; Restore backup returns all of them. Nothing touches a running game."));
			if (BlockBtn(L::T("Open") + "##opennv", true, true, 20))
			{
				s.page = (int)PageId::NvDriver;
				s.pageTool = t.id;
				s.nvAsked = false;
			}
			break;
		case Kind::Page:
		default:
			if (BlockBtn(L::T("Open") + "##openpage", true, true, 20))
			{
				s.page = (int)t.page;
				s.pageTool = t.id;
				Show(s.page);
			}
			break;
		}
		ui::Space(20);
	}
	ImGui::EndChild();
	ImGui::PopID();
}

void Shell::DrawRules()
{
	ToolsState& s = TS(tools_);
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float line = std::max(1.0f, std::round(ui::S(1)));
	Sec(L::T("Rules") + "  \xC2\xB7  " + L::T("top-down"));
	int del = -1, edit = -1, toggle = -1, move = -1, moveTo = -1;
	bool prioChanged = false;
	for (int i = 0; i < (int)s.rules.size(); i++)
	{
		Rule& rule = s.rules[(size_t)i];
		ImGui::PushID(i);
		float w = ui::AvailW();
		ImRect r = ui::Place(ImVec2(w, std::round(ui::S(58))));
		ImVec2 after = ImGui::GetCursorScreenPos();
		float op = rule.enabled ? 1.0f : 0.45f;
		float xIcons = r.Max.x - ui::S(52);
		float xSel = xIcons - ui::S(8) - ui::S(112);
		// 2.1.2-test1: up / down arrows on the left change the order (the first rule that fits wins)
		const float x0 = r.Min.x + ui::S(22);
		float nameW = xSel - x0 - ui::S(8);
		for (int d = -1; d <= 1; d += 2)
		{
			const int to = i + d;
			if (to < 0 || to >= (int)s.rules.size()) continue;
			ImRect ar(ImVec2(r.Min.x, r.Min.y + ui::S(d < 0 ? 7 : 30)), ImVec2(r.Min.x + ui::S(16), r.Min.y + ui::S(d < 0 ? 27 : 50)));
			bool hov = false;
			if (Hit(d < 0 ? "##up" : "##down", ar, &hov)) { move = i; moveTo = to; }
			ImVec2 c = ar.GetCenter();
			float a = ui::S(4.5f);
			if (d < 0) dl->AddTriangleFilled(ImVec2(c.x - a, c.y + a * 0.6f), ImVec2(c.x + a, c.y + a * 0.6f), ImVec2(c.x, c.y - a * 0.6f), ui::C(hov ? "Strong" : "Dim"));
			else dl->AddTriangleFilled(ImVec2(c.x - a, c.y - a * 0.6f), ImVec2(c.x + a, c.y - a * 0.6f), ImVec2(c.x, c.y + a * 0.6f), ui::C(hov ? "Strong" : "Dim"));
		}
		// the name with the "by" tag, the pattern below
		std::string by = rule.match == "module" ? L::T("Module") : L::T("Name");
		ImVec2 bs = ui::LblSize(by, 8, 0.1f);
		float tagW = bs.x + ui::S(8);
		float tw = std::max(0.0f, nameW - tagW - ui::S(8));
		ImRect nr = ui::TextFit(dl, ImVec2(x0, r.Min.y + ui::S(10)), ui::Face::Ui, ui::Weight::Medium, 12, ui::C("Strong", op), rule.shown, tw, ImGui::GetID("##n"));
		float tx = std::min(nr.Max.x, x0 + tw) + ui::S(8);
		ImRect tr(ImVec2(std::round(tx), std::round(r.Min.y + ui::S(11))), ImVec2(std::round(tx + tagW), std::round(r.Min.y + ui::S(11) + bs.y + ui::S(4))));
		ui::DrawBorder(dl, tr, 0, ui::C("Line2"), 1, 2);
		ui::LblAt(dl, ImVec2(tr.Min.x + ui::S(4), tr.GetCenter().y - bs.y / 2), by, ui::C("Dim", op), 8, 0.1f);
		ui::TextFit(dl, ImVec2(x0, r.Min.y + ui::S(30)), ui::Face::Mono, ui::Weight::Normal, 10, ui::C("Dim", op), rule.pattern, nameW, ImGui::GetID("##p"));
		// the priority and what it found
		if ((size_t)i < s.cPrio.size())
		{
			ImGui::SetCursorScreenPos(ImVec2(std::round(xSel), std::round(r.Min.y + ui::S(8))));
			ui::Box bx(xSel, xSel + ui::S(112));
			if (s.cPrio[(size_t)i].Draw("##prio"))
			{
				rule.prio = s.cPrio[(size_t)i].Key();
				prioChanged = true;
			}
		}
		std::string found = L::T("Found") + " " + (rule.hits < 0 ? "\xE2\x80\x93" : std::to_string(rule.hits));
		if (rule.refused > 0) found += " \xC2\xB7 " + L::F("refused {0}", {std::to_string(rule.refused)});
		ImVec2 fs = ui::LblSize(found, 8.5f, 0.1f);
		ui::LblAt(dl, ImVec2(xSel + ui::S(112) - fs.x, r.Min.y + ui::S(40)), found, ui::C(rule.refused > 0 ? "Warn" : "Dim", op), 8.5f, 0.1f, ui::Weight::Normal);
		int k = RowIcons(r, 9, rule.shown + "|" + rule.pattern);
		if (k == 1) edit = i;
		if (k == 2) del = i;
		// a click on the name switches the rule on and off
		if (Hit("##tog", ImRect(ImVec2(x0, r.Min.y), ImVec2(xSel - ui::S(8), r.Max.y)))) toggle = i;
		dl->AddRectFilled(ImVec2(r.Min.x, r.Max.y - line), r.Max, ui::C("Hair"));
		ImGui::SetCursorScreenPos(after);
		ImGui::PopID();
	}
	if (s.rules.empty()) ui::Text(L::T("No rules yet: the game's threads keep their own priorities."), 12, "Dim", false, true);
	NoteBox(L::T("The first rule that fits wins. New threads are picked up every 2 seconds. A click on a rule's name switches it off and on; the arrows on the left move it up and down."));
	if (!s.err.empty() && s.edit == -2) ui::Text(s.err, 11, "Error", false, true, ui::Thick(0, 8, 0, 0));
	if (prioChanged) SaveProfile(s);
	if (move >= 0 && moveTo >= 0 && move < (int)s.rules.size() && moveTo < (int)s.rules.size())
	{
		std::swap(s.rules[(size_t)move], s.rules[(size_t)moveTo]);
		if (move < (int)s.cPrio.size() && moveTo < (int)s.cPrio.size()) std::swap(s.cPrio[(size_t)move], s.cPrio[(size_t)moveTo]);
		SaveProfile(s);
	}
	if (toggle >= 0)
	{
		s.rules[(size_t)toggle].enabled = !s.rules[(size_t)toggle].enabled;
		SaveProfile(s);
	}
	if (del >= 0)
	{
		s.rules.erase(s.rules.begin() + del);
		s.edit = -2;
		SaveProfile(s);
	}
	auto start = [&](int index) {
		s.edit = index;
		s.err.clear();
		Rule r;
		if (index >= 0) r = s.rules[(size_t)index];
		else { r.match = "desc"; r.prio = "above"; }
		s.eTitle = r.shown == r.pattern ? r.title : r.shown;
		s.ePattern = r.pattern;
		const json::Value& o = s.d["options"];
		auto mk = [](std::vector<ui::Opt> items, const std::string& key) {
			ui::Combo c(150, std::move(items));
			c.height = 26;
			c.margin = ui::Thick(0);
			if (!c.Select(key)) c.SetIndex(0);
			return c;
		};
		s.eMatch = mk(Opts(o["match"]), r.match);
		s.ePrio = mk(Opts(o["prio"]), r.prio);
		s.eBoost = mk(Opts(o["boost"]), r.boost);
		s.eWhich = mk(Opts(o["which"]), r.tid);
		std::vector<ui::Opt> cores;
		cores.emplace_back("", L::T("Do not set"));
		int n = std::clamp(bridge::Topo()["logical"].Int(16), 1, 64);
		for (int i = 0; i < n; i++) cores.emplace_back(std::to_string(i), L::F("Processor {0}", {std::to_string(i)}));
		s.eIdeal = mk(cores, r.ideal);
	};
	if (edit >= 0) start(edit);
	if (s.edit == -2)
	{
		if (BlockBtn(L::T("Add a rule") + "##addrule", true, true, 14)) start(-1);
		if (s.d["profile"]["own"].Bool())
		{
			ui::ButtonStyle b = ui::BtnStyle(0);
			b.width = -1;
			b.height = 32;
			b.margin = ui::Thick(0, 8, 0, 0);
			if (ui::ConfirmBtn("resetrules", L::T("Reset to the factory profile"), b))
			{
				bridge::OptProfileReset(s.game);
				LoadOpt(s, true);
			}
		}
		return;
	}
	// ---- one rule
	Sec(s.edit == -1 ? L::T("New rule") : L::T("Rule"));
	ui::Text(L::T("Name"), 11, "Dim", false, false, ui::Thick(0, 0, 0, 5));
	ui::Input("##etitle", s.eTitle, ui::AvailW() / ui::Dpi(), ui::Thick(0, 0, 0, 10), 40);
	ui::Text(L::T("Pattern (* = any text)"), 11, "Dim", false, false, ui::Thick(0, 0, 0, 5));
	ui::Input("##epattern", s.ePattern, ui::AvailW() / ui::Dpi(), ui::Thick(0, 0, 0, 4), 80);
	ImRect row = CtlRow(L::T("Find by"), 150);
	ComboAt(row, s.eMatch, "##ematch");
	row = CtlRow(L::T("Priority"), 150);
	ComboAt(row, s.ePrio, "##eprio");
	row = CtlRow(L::T("Priority boost"), 150);
	ComboAt(row, s.eBoost, "##eboost");
	row = CtlRow(L::T("Preferred core"), 150);
	ComboAt(row, s.eIdeal, "##eideal");
	row = CtlRow(L::T("Which threads"), 150);
	ComboAt(row, s.eWhich, "##ewhich");
	if (!s.err.empty()) ui::Text(s.err, 11, "Error", false, true, ui::Thick(0, 6, 0, 0));
	if (BlockBtn(L::T("Save the rule") + "##esave", true))
	{
		std::vector<Rule> before = s.rules;
		Rule r;
		if (s.edit >= 0 && s.eTitle == s.rules[(size_t)s.edit].shown) r.title = s.rules[(size_t)s.edit].title;
		else r.title = s.eTitle;
		r.match = s.eMatch.Key();
		r.pattern = s.ePattern;
		r.prio = s.ePrio.Key();
		r.boost = s.eBoost.Key();
		r.ideal = s.eIdeal.Key();
		r.tid = s.eWhich.Key();
		r.enabled = s.edit >= 0 ? s.rules[(size_t)s.edit].enabled : true;
		if (s.edit >= 0) s.rules[(size_t)s.edit] = r;
		else s.rules.push_back(r);
		json::Value res = bridge::OptProfileSave(ProfileJson(s));
		if (res["ok"].Bool())
		{
			s.edit = -2;
			s.err.clear();
			LoadOpt(s, true);
		}
		else
		{
			s.err = res["error"].Str();
			s.rules = before;
		}
	}
	if (BlockBtn(L::T("Cancel") + "##ecancel", false))
	{
		s.edit = -2;
		s.err.clear();
	}
}

// ================================================================ the search (Ctrl+K)

void Shell::DrawPalette(ImRect body)
{
	ToolsState& s = TS(tools_);
	if (!s.palette) return;
	ImGuiViewport* vp = ImGui::GetMainViewport();
	ImGui::SetNextWindowPos(vp->Pos);
	ImGui::SetNextWindowSize(vp->Size);
	ImGui::PushStyleColor(ImGuiCol_WindowBg, ui::C4("Overlay"));
	ImGui::Begin("##palette", nullptr, ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoSavedSettings);
	ImGui::PopStyleColor();
	ui::PushFont(ui::Face::Ui, ui::Weight::Normal, ui::FsBody);
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float w = std::min(ui::S(520), body.GetWidth() - ui::S(40));
	float rowH = std::round(ui::S(44));
	std::vector<const Tool*> hits;
	std::string q = ui::Upper(s.query, false);
	for (const Tool& t : kTools)
	{
		std::string hay = ui::Upper(L::T(t.name) + " " + L::T(t.desc) + " " + CatName(t.cat), false);
		if (q.empty() || hay.find(q) != std::string::npos) hits.push_back(&t);
	}
	int shown = std::min<int>((int)hits.size(), 8);
	if (ImGui::IsKeyPressed(ImGuiKey_DownArrow)) s.hit++;
	if (ImGui::IsKeyPressed(ImGuiKey_UpArrow)) s.hit--;
	s.hit = std::clamp(s.hit, 0, std::max(0, shown - 1));
	float h = ui::S(52) + rowH * (float)std::max(1, shown) + ui::S(34);
	ImRect p(ImVec2(std::round(body.GetCenter().x - w / 2), std::round(body.Min.y + ui::S(70))), ImVec2(std::round(body.GetCenter().x + w / 2), std::round(body.Min.y + ui::S(70) + h)));
	ui::DrawBorder(dl, p, ui::C("Bg"), ui::C("Line2"), 1, ui::Radius);
	bool close = ImGui::IsKeyPressed(ImGuiKey_Escape) || (ImGui::IsMouseClicked(0) && !p.Contains(ImGui::GetMousePos()));
	ImGui::SetCursorScreenPos(p.Min + ui::S(12, 11));
	{
		ui::Box bx(p.Min.x + ui::S(12), p.Max.x - ui::S(12));
		if (ImGui::IsWindowAppearing()) ImGui::SetKeyboardFocusHere();
		if (ui::Input("##palq", s.query, (w - ui::S(24)) / ui::Dpi(), ui::Thick(0), 60)) s.hit = 0;
	}
	float y = p.Min.y + ui::S(52);
	dl->AddRectFilled(ImVec2(p.Min.x, y - 1), ImVec2(p.Max.x, y), ui::C("Line"));
	int open = 0;
	for (int i = 0; i < shown; i++)
	{
		const Tool& t = *hits[(size_t)i];
		ImRect row(ImVec2(p.Min.x + 1, y), ImVec2(p.Max.x - 1, y + rowH));
		bool hov = false;
		ImGui::PushID(t.id);
		if (Hit("##pal", row, &hov)) open = t.id;
		ImGui::PopID();
		if (i == s.hit) dl->AddRectFilled(row.Min, row.Max, ui::C("Panel"));
		else if (hov) dl->AddRectFilled(row.Min, row.Max, ui::C("Panel2"));
		ui::LblAt(dl, ImVec2(row.Min.x + ui::S(14), row.GetCenter().y - ui::FontPx(ui::Face::Mono, 10) / 2), Pad(t.id), ui::C("Faint"), 10, 0.0f, ui::Weight::Normal);
		ImVec2 ns = ui::Measure(ui::Face::Ui, ui::Weight::Medium, 13, L::T(t.name));
		ui::TextAt(dl, ImVec2(row.Min.x + ui::S(46), row.GetCenter().y - ns.y / 2), ui::Face::Ui, ui::Weight::Medium, 13, ui::C("Strong"), L::T(t.name));
		std::string c = CatName(t.cat);
		ImVec2 cs = ui::LblSize(c, 10, 0.1f);
		ui::LblAt(dl, ImVec2(row.Max.x - ui::S(14) - cs.x, row.GetCenter().y - cs.y / 2), c, ui::C("Dim"), 10, 0.1f, ui::Weight::Normal);
		y += rowH;
	}
	if (shown == 0)
	{
		ui::TextAt(dl, ImVec2(p.Min.x + ui::S(14), y + ui::S(13)), ui::Face::Ui, ui::Weight::Normal, 12, ui::C("Dim"), L::T("Nothing found"));
		y += rowH;
	}
	dl->AddRectFilled(ImVec2(p.Min.x, y), ImVec2(p.Max.x, y + 1), ui::C("Line"));
	ui::LblAt(dl, ImVec2(p.Min.x + ui::S(14), y + ui::S(12)), "Enter  " + L::T("open") + "     Esc  " + L::T("close"), ui::C("Dim"), 9.5f, 0.1f, ui::Weight::Normal);
	if (!open && shown > 0 && ImGui::IsKeyPressed(ImGuiKey_Enter)) open = hits[(size_t)s.hit]->id;
	ui::PopFont();
	ImGui::End();
	if (open)
	{
		s.palette = false;
		s.view = 0;
		s.cat = "ALL";
		OpenTool(open);
	}
	else if (close) s.palette = false;
}

// ================================================================ the settings block
namespace {

/// The Windows Open dialog for one file of a type; "" when cancelled. UTF-8 full path.
std::string PickOpenFile(const wchar_t* filterName, const wchar_t* pattern, const wchar_t* ext, const std::string& titleUtf8)
{
	std::string out;
	HRESULT ci = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
	IFileOpenDialog* d = nullptr;
	if (SUCCEEDED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&d))))
	{
		COMDLG_FILTERSPEC f[] = {{filterName, pattern}};
		d->SetFileTypes(1, f);
		d->SetDefaultExtension(ext);
		FILEOPENDIALOGOPTIONS o = 0;
		d->GetOptions(&o);
		d->SetOptions(o | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
		std::wstring title(MultiByteToWideChar(CP_UTF8, 0, titleUtf8.c_str(), (int)titleUtf8.size(), nullptr, 0), L'\0');
		MultiByteToWideChar(CP_UTF8, 0, titleUtf8.c_str(), (int)titleUtf8.size(), title.data(), (int)title.size());
		d->SetTitle(title.c_str());
		if (SUCCEEDED(d->Show(app::Hwnd())))
		{
			IShellItem* it = nullptr;
			if (SUCCEEDED(d->GetResult(&it)))
			{
				PWSTR p = nullptr;
				if (SUCCEEDED(it->GetDisplayName(SIGDN_FILESYSPATH, &p)) && p)
				{
					int n = WideCharToMultiByte(CP_UTF8, 0, p, -1, nullptr, 0, nullptr, nullptr);
					if (n > 1)
					{
						out.resize((size_t)n - 1);
						WideCharToMultiByte(CP_UTF8, 0, p, -1, out.data(), n, nullptr, nullptr);
					}
					CoTaskMemFree(p);
				}
				it->Release();
			}
		}
		d->Release();
	}
	if (ci == S_OK || ci == S_FALSE) CoUninitialize();
	return out;
}

/// The preview came back: a tick per section (machine-specific ones start unticked), or the error as the note.
void TrPreview(ToolsState& s, const json::Value& j)
{
	if (!j["ok"].Bool())
	{
		s.trJ = json::Value();
		s.trNote = j["error"].Str();
		s.trErr = true;
		return;
	}
	s.trJ = j;
	s.trTick.clear();
	for (const json::Value& sec : j["sections"].Arr()) s.trTick.push_back(sec["ticked"].Bool());
	s.trNote.clear();
	s.trErr = false;
}

} // namespace

void Shell::DrawSettingsBlock(ImRect r)
{
	ToolsState& s = TS(tools_);
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float line = std::max(1.0f, std::round(ui::S(1)));
	json::Value jr;
	if (!s.setLoaded)
	{
		s.setJ = bridge::SettingsState();
		std::vector<ui::Opt> langs;
		for (const json::Value& o : s.setJ["languages"].Arr()) langs.emplace_back(o["key"].Str(), o["label"].Str());
		s.cLang = ui::Combo(150, langs);
		s.cLang.height = 28;
		s.cLang.Select(s.setJ["lang"].Str());
		s.autoReady = false;
		s.autoRead.Start(bridge::AutostartRead());
		if (!s.autoRead.Running()) s.autoReady = true;
		s.updAt = -10;
		s.keyState.clear();
		s.setLoaded = true;
	}
	if (s.autoRead.Poll(jr) || s.autoSet.Poll(jr))
	{
		s.autoOn = jr["exists"].Bool();
		s.autoReady = true;
	}
	double now = app::Now();
	if (s.updJob.Poll(jr) && jr.IsObj())
	{
		s.updJ = jr;
		s.checkUpd = s.updJ["enabled"].Bool(true);
		if (s.keyState.empty()) s.keyState = s.updJ["tester"]["state"].Str();
	}
	if (now - s.updAt > 1.0 && !s.updJob.Running())
	{
		s.updAt = now;
		s.updJob.Start(bridge::StartGet("update"));
	}
	if (s.keySave.Poll(jr))
	{
		s.keyState = jr["state"].Str();
		if (jr["ok"].Bool()) s.keyTyped.clear();
		s.updAt = -10;
	}
#ifdef DOS_UI_SHOT
	// screenshots only: DOS_SHOT_SETIMP=1 opens the import preview of a sample file made on another PC
	if (getenv("DOS_SHOT_SETIMP") && !s.trJ.IsObj())
	{
		static bool shotOnce = false;
		if (!shotOnce)
		{
			shotOnce = true;
			TrPreview(s, bridge::SettingsImportPreview("", R"({"format":"domainos-toolbox-settings","version":1,"toolbox":"2.1.1-test5","created":"2026-12-10T18:00:00Z","cpu":"13600KF","gpu":"RTX 4070 SUPER","sections":{"program":{"Language":"en","LiveIrq":"true","HomeCharts":"false","ToolsFav":"1,5,12,18","TesterKey":"DOST-X"},"auto":{"ReapplyMs":"5000","Top5Prio":"false"},"games":{"WatchList":"cs2.exe, FortniteClient-Win64-Shipping.exe, r5apex_dx12.exe","profiles":[{"exe":"cs2.exe","class":"normal","io":"normal","mem":"normal","eco":"off","boost":"","rules":[{"title":"Main thread","match":"desc","pattern":"*MainThrd*","prio":"highest","boost":"","ideal":"","tid":"","enabled":true},{"title":"Render","match":"desc","pattern":"*RenderThread*","prio":"above","boost":"","ideal":"","tid":"","enabled":true}]}]},"cpu":{"settings":{"MaskName":"pcores","MaskNoSmt":"true","GameSetsOn":"true","GameSetsMask":"FFF0"},"programs":{"discord.exe":"F0000","obs64.exe":"F00000"}},"gpu":{"profiles":[{"name":"Daily +150","core_mhz":150,"mem_mhz":1000,"volt_pct":0,"power_pct":10,"volt_mv":0,"vendor":"nvidia"}],"undervolt":{"offset_mhz":175,"limit_mhz":2700}},"extras":{}}})"));
		}
	}
#endif
	// ---------------------------------------------------------------- the import preview (over the three columns)
	if (s.trJ.IsObj())
	{
		const json::Value p = s.trJ;   // a copy: an import below replaces s.trJ in the middle of the frame
		float w = std::min(ui::S(820), r.GetWidth() - ui::S(48));
		float x0 = std::round(r.GetCenter().x - w / 2);
		ImGui::SetCursorScreenPos(ImVec2(x0, r.Min.y + ui::S(20)));
		ImGui::BeginChild("##trov", ImVec2(w, r.GetHeight() - ui::S(28)), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
		ImDrawList* od = ImGui::GetWindowDrawList();
		{
			ui::Box bx(x0, x0 + w - ui::S(14));   // closed before EndChild (its group must end inside the child)
			const json::Value& src = p["source"];
			const json::Value& here = p["here"];
			ui::Lbl(L::T("Import settings"), "Dim", ui::Thick(0, 0, 0, 8));
			ui::TextStyle h;
			h.size = 20;
			h.weight = ui::Weight::Medium;
			h.brush = "Strong";
			h.wrap = true;
			ui::TextEx(L::F("From Toolbox {0}, {1}", {src["toolbox"].Str().empty() ? L::T("unknown") : src["toolbox"].Str(), src["created"].Str()}), h);
			auto hw = [](const json::Value& o) {
				std::string c = o["cpu"].Str().empty() ? L::T("unknown") : o["cpu"].Str();
				std::string g = o["gpu"].Str().empty() ? L::T("unknown") : o["gpu"].Str();
				return c + " / " + g;
			};
			ui::Text(L::F("Made on {0}. This PC: {1}.", {hw(src), hw(here)}), 12.5f, "Text", false, true, ui::Thick(0, 6, 0, 6));
			ui::Text(L::T("Tick the sections to import. Sections tied to this PC's processor or graphics card start unticked."), 12, "Dim", false, true, ui::Thick(0, 0, 0, 6));
			for (const json::Value& sk : p["skipped"].Arr()) ui::Text(sk.Str(), 11.5f, "Warn", false, true, ui::Thick(0, 2, 0, 0));
			float cw = ui::AvailW();
			auto rowOut = [&](const std::string& name, const std::string& was, const std::string& nw, int k) {
				ImRect rr = ui::Place(ImVec2(cw, std::round(ui::S(28))));
				float y = rr.GetCenter().y - ui::FontPx(ui::Face::Ui, 12.5f) / 2;
				float vw = std::round(std::min(ui::S(190), cw * 0.27f));
				float nameW = cw - ui::S(26) - vw * 2 - ui::S(40);
				std::string id = std::to_string(k);
				ui::TextFit(od, ImVec2(rr.Min.x + ui::S(26), y), ui::Face::Ui, ui::Weight::Normal, 12.5f, ui::C("Text"), name, nameW, ImGui::GetID(("##trn" + id).c_str()));
				float vx = rr.Max.x - vw * 2 - ui::S(30);
				ui::TextFit(od, ImVec2(vx, y + ui::S(1)), ui::Face::Mono, ui::Weight::Normal, 11, ui::C("Dim"), was, vw, ImGui::GetID(("##tro" + id).c_str()));
				ui::TextAt(od, ImVec2(vx + vw + ui::S(8), y + ui::S(1)), ui::Face::Mono, ui::Weight::Normal, 11, ui::C("Dim"), "\xE2\x86\x92");
				ui::TextFit(od, ImVec2(vx + vw + ui::S(30), y + ui::S(1)), ui::Face::Mono, ui::Weight::Normal, 11, ui::C("Accent"), nw, vw, ImGui::GetID(("##trv" + id).c_str()));
				od->AddRectFilled(ImVec2(rr.Min.x + ui::S(26), rr.Max.y - line), rr.Max, ui::C("Line"));
			};
			int si = 0, rk = 0, ticked = 0;
			for (const json::Value& sec : p["sections"].Arr())
			{
				if ((size_t)si >= s.trTick.size()) break;
				Sec(sec["name"].Str());
				int n = sec["changes"].Int();
				bool machine = sec["machine"].Bool();
				std::string label = n > 0 ? L::F("Import this section (changes: {0})", {std::to_string(n)}) : L::T("No changes in this section");
				std::string hint = machine ? sec["why"].Str() : sec["note"].Str();
				ImGui::PushID(si);
				bool v = s.trTick[(size_t)si] && n > 0;
				if (ui::CheckRow("##trtick", label, hint, v, n > 0)) s.trTick[(size_t)si] = v;
				ImGui::PopID();
				if (machine && !sec["note"].Str().empty()) ui::Text(sec["note"].Str(), 11.5f, "Dim", false, true, ui::Thick(26, 4, 0, 4));
				for (const json::Value& rw : sec["rows"].Arr()) rowOut(rw["name"].Str(), rw["was"].Str(), rw["will"].Str(), rk++);
				if (s.trTick[(size_t)si] && n > 0) ticked++;
				si++;
			}
			NoteBox(L::T("Before the import the current settings are saved. Undo import on this page puts them back. GPU values only go to the profile list; nothing is applied to the card."));
			ui::ButtonStyle b = ui::BtnStyle(0);
			b.width = -1;
			b.height = 34;
			b.margin = ui::Thick(0, 16, 0, 0);
			b.enabled = ticked > 0;
			ui::Primary(b, true);
			if (ui::Button(L::F("Import the ticked sections: {0}", {std::to_string(ticked)}) + "##trok", b))
			{
				std::string secs;
				int i = 0;
				for (const json::Value& sec : p["sections"].Arr())
				{
					if ((size_t)i < s.trTick.size() && s.trTick[(size_t)i] && sec["changes"].Int() > 0) secs += (secs.empty() ? "" : ",") + json::Quote(sec["key"].Str());
					i++;
				}
				json::Value res = bridge::SettingsImportApply("[" + secs + "]");
				s.trJ = json::Value();
				s.trErr = !res["ok"].Bool();
				s.trNote = s.trErr ? res["error"].Str() : L::T("Settings imported. Undo import puts back the settings from before.");
				s.trLater.clear();
				L::Reload();
				SettingsReplaced(s);
			}
			if (BlockBtn(L::T("Cancel") + "##trcancel", false))
			{
				bridge::SettingsImportCancel();
				s.trJ = json::Value();
			}
			ui::Space(20);
		}
		ImGui::EndChild();
		return;
	}
	float cw = std::floor(r.GetWidth() / 3);
	auto head = [](const std::string& label, bool first) {
		if (first) ui::Lbl(label, "Dim", ui::Thick(0, 0, 0, 12));
		else Sec(label);
	};
	auto note = [](const std::string& t, const char* brush = "Dim") {
		if (!t.empty()) ui::Text(t, 11.5f, brush, false, true, ui::Thick(0, 8, 0, 0));
	};
	for (int c = 0; c < 3; c++)
	{
		ImRect col(ImVec2(r.Min.x + cw * (float)c, r.Min.y), ImVec2(c == 2 ? r.Max.x : r.Min.x + cw * (float)(c + 1), r.Max.y));
		if (c) dl->AddRectFilled(ImVec2(col.Min.x, col.Min.y), ImVec2(col.Min.x + line, col.Max.y), ui::C("Line"));
		ImGui::SetCursorScreenPos(col.Min);
		ImGui::PushID(c);
		ImGui::BeginChild("##setcol", col.GetSize(), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
		ImGui::SetCursorPos(ui::S(24, 20));   // window-local, so the column scrolls
		{
			ui::Box box(col.Min.x + ui::S(24), col.Max.x - ui::S(24));
			if (c == 0)
			{
				head(L::T("Program"), true);
				ImRect row = CtlRow(L::T("Language"), 150);
				if (ComboAt(row, s.cLang, "##lang") && s.cLang.Key() != s.setJ["lang"].Str())
				{
					bridge::LanguageSet(s.cLang.Key());
					s.setLoaded = false;
				}
				row = CtlRow(L::T("Start with Windows"), 40);
				if (SwitchAt(row, "##autostart", s.autoOn, s.autoReady && !s.autoSet.Running()))
				{
					s.autoOn = !s.autoOn;
					s.autoSet.Start(bridge::AutostartSet(s.autoOn));
				}
				row = CtlRow(L::T("Check for updates"), 40);
				if (SwitchAt(row, "##checkupd", s.checkUpd))
				{
					s.checkUpd = !s.checkUpd;
					bridge::CheckUpdates(s.checkUpd);
					s.updAt = -10;
				}
				int fi = 0;
				for (const json::Value& f : s.setJ["functions"].Arr())
				{
					ImGui::PushID(fi++);
					bool v = f["value"].Bool();
					row = CtlRow(f["label"].Str(), 40);
					if (SwitchAt(row, "##fn", v))
					{
						bridge::SettingToggle(f["key"].Str().c_str(), !v);
						s.setLoaded = false;
					}
					ImGui::PopID();
				}
				head(L::T("Facts"), false);
				MetaRow(L::T("Version"), facts_["version"].Str());
				if (!facts_["cpu"].Str().empty()) MetaRow(L::T("Processor"), facts_["cpu"].Str());
				if (!facts_["gpu"].Str().empty()) MetaRow(L::T("Graphics card"), facts_["gpu"].Str());
				if (BlockBtn(L::T("Open the log folder") + "##openlog", false, true, 14)) bridge::OpenLog();
			}
			else if (c == 1)
			{
				const json::Value& u = s.updJ;
				const json::Value& t = u["toolbox"];
				head(L::T("Updates"), true);
				Stats({{L::T("Installed"), u["installed"].Str()}, {L::T("Available"), u["available"].Str().empty() ? std::string("\xE2\x80\x94") : u["available"].Str()}});
				note(u["when"].Str());
				if (t.IsObj()) note(t["notes"].Str(), "Text");
				if (u["busy"].IsStr()) note(u["busy"].Str(), "Accent");
				if (u["can_cancel"].Bool() && BlockBtn(L::T("Cancel") + "##updcancel", false))
				{
					bridge::UpdateCancel();
					s.updAt = -10;
				}
				if (u["error"].IsStr()) note(u["error"].Str(), "Warn");
				if (t.IsObj())
				{
					if (BlockBtn(L::T("Update") + "##install", true, t["can_update"].Bool(), 14)) bridge::UpdateInstall();
					note(t["note"].Str());
				}
				if (BlockBtn(L::T("Check now") + "##chknow", false, true, 12))
				{
					bridge::UpdateCheckNow();
					s.updAt = -10;
				}
				if (u["prev"].Bool())
				{
					ui::ButtonStyle b = ui::BtnStyle(0);
					b.width = -1;
					b.height = 32;
					b.margin = ui::Thick(0, 8, 0, 0);
					if (ui::ConfirmBtn("rollback", L::T("Return to the previous version"), b)) bridge::UpdateRollback();
				}
				head(L::T("Test builds"), false);
				const json::Value& tk = u["tester"];
				note(u["this_text"].Str());
				ui::Text(L::T("Testers get a key in the closed Discord channel. With the key Toolbox also receives the test builds; without it, only stable releases."), 11.5f, "Dim", false, true, ui::Thick(0, 8, 0, 10));
				ui::Input("##testerkey", s.keyTyped, ui::AvailW() / ui::Dpi(), ui::Thick(0), 80);
				if (BlockBtn(L::T("Save key") + "##savekey", false, !s.keySave.Running() && !s.keyTyped.empty()))
				{
					s.keyState = L::T("Checking the key…");
					s.keySave.Start(bridge::TesterKeySave(s.keyTyped));
				}
				note(s.keyState, tk["on"].Bool() ? "Accent" : "Dim");
				if (tk["channel_visible"].Bool() && BlockBtn(tk["channel_button"].Str() + "##channel", false))
				{
					bridge::TesterChannel();
					s.keyState.clear();
					s.updAt = -10;
				}
				if (tk["on"].Bool() || tk["channel_visible"].Bool())
				{
					if (BlockBtn(L::T("Remove key") + "##rmkey", false))
					{
						bridge::TesterKeyRemove();
						s.keyState.clear();
						s.updAt = -10;
					}
				}
			}
			else
			{
				head(L::T("Settings file"), true);
				ui::Text(L::T("All your Toolbox settings in one file: games and their profiles, switches, masks and cores, saved profiles, GPU profiles. No keys, backups or logs."), 11.5f, "Dim", false, true);
				if (BlockBtn(L::T("Export settings") + "##trexp", true, true, 12))
				{
					json::Value res = bridge::SettingsExport();
					s.trErr = !res["ok"].Bool();
					s.trNote = s.trErr ? res["error"].Str() : L::F("Saved to {0}", {res["file"].Str()});
				}
				if (BlockBtn(L::T("Copy as text") + "##trcopy", false))
				{
					ImGui::SetClipboardText(bridge::SettingsText().c_str());
					s.trErr = false;
					s.trNote = L::T("Copied. Paste it into Discord or a text file; Paste text imports it.");
				}
				if (BlockBtn(L::T("Import settings") + "##trimp", false))
				{
					std::string f = PickOpenFile(L"Domain OS Toolbox settings (*.dostb)", L"*.dostb", L"dostb", L::T("Choose a settings file"));
					if (!f.empty()) TrPreview(s, bridge::SettingsImportPreview(f, ""));
				}
				if (BlockBtn(L::T("Paste text") + "##trpaste", false))
				{
					const char* c = ImGui::GetClipboardText();
					if (c == nullptr || *c == 0)
					{
						s.trErr = true;
						s.trNote = L::T("The clipboard holds no text");
					}
					else TrPreview(s, bridge::SettingsImportPreview("", c));
				}
				if (s.setJ["undo_import"].Bool())
				{
					ui::ButtonStyle b = ui::BtnStyle(0);
					b.width = -1;
					b.height = 32;
					b.margin = ui::Thick(0, 8, 0, 0);
					const char* later = nullptr;
					if (!s.trLater.empty())
					{
						std::string list;
						for (size_t i = 0; i < s.trLater.size() && i < 6; i++) list += (i ? ", " : "") + s.trLater[i];
						if (s.trLater.size() > 6) list += ", \xE2\x80\xA6";
						ui::Text(L::F("You changed these after the import: {0}.", {list}), 12, "Strong", false, true, ui::Thick(0, 12, 0, 0));
						if (BlockBtn(L::T("Undo the import, keep these") + "##trkeep", true)) later = "keep";
						if (BlockBtn(L::T("Put these back too") + "##trback", false)) later = "back";
						if (BlockBtn(L::T("Cancel") + "##trno", false)) s.trLater.clear();
					}
					else if (ui::ConfirmBtn("trundo", L::T("Undo import"), b)) later = "";
					else if (!s.setJ["undo_import_day"].Str().empty()) note(L::F("Back to the settings of {0}. Only what the import changed.", {s.setJ["undo_import_day"].Str()}));
					if (later)
					{
						json::Value res = bridge::SettingsImportUndo(later);
						s.trLater.clear();
						for (const json::Value& n : res["changed"].Arr()) s.trLater.push_back(n.Str());
						if (!res["ask"].Bool())
						{
							s.trErr = !res["ok"].Bool();
							s.trNote = s.trErr ? res["error"].Str() : L::T("The settings from before the import are back.");
							L::Reload();
							SettingsReplaced(s);
						}
						else s.trNote.clear();
					}
				}
				note(s.trNote, s.trErr ? "Warn" : "Text");
				head(L::T("Factory reset"), false);
				ui::Text(L::T("Puts everything back, deletes the settings, presets, autostart and data, then closes Toolbox."), 11.5f, "Dim", false, true);
				{
					ui::ButtonStyle b = ui::BtnStyle(0);
					b.width = -1;
					b.height = 32;
					b.margin = ui::Thick(0, 14, 0, 0);
					if (ui::ConfirmBtn("factory", L::T("Factory reset"), b))
					{
						json::Value res = bridge::FactoryReset();
						s.resetErr = res["ok"].Bool(true) ? "" : res["error"].Str();
					}
					note(s.resetErr, "Error");
				}
				const json::Value& p = s.updJ["playbook"];
				const bool viaSetup = p.IsObj() && p["setup"].Bool(false);   // 2.1.2: Domain OS comes as Domain OS Setup
				head(viaSetup ? std::string("Domain OS") : L::T("Domain OS playbook"), false);
				if (p.IsObj())
				{
					MetaRow(L::T("Available"), s.updJ["playbook_available"].Str());
					note(p["notes"].Str(), "Text");
					if (p["file"].IsStr())
					{
						if (BlockBtn(L::T("Show the file") + "##pbshow", false, true, 12)) bridge::PlaybookShow();
					}
					else
					{
						if (BlockBtn((viaSetup ? L::T("Download and start Setup") : L::T("Download")) + "##pbdl", false, true, 12)) bridge::PlaybookDownload();
						if (BlockBtn(L::T("Open the website") + "##pbsite", false)) bridge::PlaybookSite();
					}
					note(p["note"].Str());
				}
				else ui::Text(L::T("No newer playbook."), 11.5f, "Dim", false, true);
			}
			ui::Space(20);
		}
		ImGui::EndChild();
		ImGui::PopID();
	}
}

// ================================================================ the overclock window
void Shell::DrawGpuWindow(ImRect r)
{
	ToolsState& s = TS(tools_);
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float line = std::max(1.0f, std::round(ui::S(1)));
	json::Value jr;
	if (!s.gpuAsked)
	{
		s.gpuAsked = true;
		s.gpuJob.Start(bridge::GpuRead());
		if (!s.gpuJob.Running()) s.gpuJ = bridge::Gpu();
	}
	if (s.gpuJob.Poll(jr))
	{
		s.gpuJ = jr;
		s.gpuName.clear();
		s.gpuRename = false;
		s.gpuNewName = jr["selected"].Str();
		s.gpuUvDirty = false;
	}
#ifdef DOS_UI_SHOT
	// screenshots only: this machine has no graphics card, so the window is drawn with sample values
	if (!s.gpuJob.Running() && s.gpuJ["oc"].Int() != 3 && getenv("DOS_SHOT_TOOLPAGE"))
		s.gpuJ = json::Parse(R"J({"loaded":true,"flag_open":false,"oc":3,"oc_text":"","skipped":"","amd_note":"","selected":"Каждый день",
"now_text":"На карте сейчас: ядро +120 МГц, память +800 МГц, напряжение 0 %","limits":"Границы сообщает драйвер карты.","risk":"Слишком высокие значения дают артефакты, чёрный экран или перезапуск драйвера.","stay":"Значения остаются в драйвере после закрытия программы. Перезагрузка Windows возвращает карту к заводским.",
"tiles":[{"caption":"Curve top","value":"3 785","unit":"МГц"},{"caption":"Память","value":"8 300","unit":"МГц"},{"caption":"Температура","temp":true},{"caption":"Напряжение","value":"0","unit":"%"}],
"gpus":[{"name":"NVIDIA GeForce RTX 5060","driver":"616.56","nv_link":true,"maker_url":""}],
"profiles":[{"name":"Каждый день","core":"+120","mem":"+800","last":"0","selected":true,"at_start":true},{"name":"Максимум","core":"+180","mem":"+1200","last":"50"},{"name":"Тихий","core":"-100","mem":"0","last":"0"}],
"actions":{"at_start_label":"","note":"","note_warn":false},
"items":[{"slider":{"key":"core","label":"Смещение частоты ядра","unit":"МГц","min":0,"max":500,"step":5,"value":330,"value_text":"+330","span":"0…+500","hint":"режим андервольта: 0…500 МГц · чем выше смещение, тем ниже напряжение на пределе частоты","lo":"0","hi":"+500","applied":300}},
{"note":"В режиме андервольта записываются смещение ядра, предел частоты и смещение памяти: добавка напряжения остаётся как есть."},
{"slider":{"key":"mem","label":"Смещение частоты памяти","unit":"МГц","min":-300,"max":1500,"step":25,"value":1250,"value_text":"+1250","span":"-300…+1500","hint":"стандарт 14001 МГц · допустимо -300…1500 МГц · шаг 25 МГц · выше частота памяти не всегда даёт прирост FPS: замеряйте до и после","lo":"-300","hi":"+1500","zero":true,"zero_at":0.1667,"applied":1000,"warn_above":1000,"warn":"Поднимайте шагами по 250-500, проверяйте FPS на каждом шаге: GDDR7 может терять производительность раньше, чем появятся артефакты."}}],
"uv":{"show":true,"available":true,"why":"","on":true,"limit":2900,"seen_max":2752,"oc_warn":"Above the clock the card held under load at stock: this is an overclock, not an undervolt.","limit_lo":1545,"limit_hi":3090,"limit_hint":"допустимо 1545…3090 МГц · наибольшая частота под нагрузкой: 2752 МГц",
"explain":"Смещение ядра поднимает всю кривую напряжения; предел частоты останавливает карту на этой частоте, и она достигает её при меньшем напряжении. Чем выше смещение, тем ниже напряжение на пределе. Поднимайте смещение небольшими шагами и нажимайте «Применить».",
"state":"Действует: смещение ядра +300 МГц, предел частоты 2900 МГц, смещение памяти +1000 МГц. Подтверждается через 2 минуты без сброса драйвера.","curve_ok":true,"curve":"V/F curve: 96 points read. The curve is edited point by point: +offset up to the limit, flat at the limit above it (like a curve editor); the clock lock stays as well.",
"safety":"Новое значение подтверждается через 2 минуты без сброса драйвера. Сброс драйвера возвращает последнее подтверждённое значение; перезагрузка Windows до подтверждения возвращает карту к заводским значениям."}})J");
	if (s.gpuTemp.empty()) s.gpuTemp = "61 \xC2\xB0" "C";
	if (!s.gpuLive.IsObj()) s.gpuLive = json::Parse(R"J({"ok":true,"rev":0,"clock":"2857 МГц","power":"93.8 W","temp":"65 °C","load":"98 %","lock":"2900 МГц (Toolbox)"})J");
#endif
	// 2.1.1-test4: a copy (it shares the parsed storage), not a reference: reload() below replaces s.gpuJ in the
	// middle of the frame (a slider moved, a profile picked) and every reference into the old value (d["uv"],
	// d["actions"], the loops over d's arrays) then pointed into freed map nodes. The owner's crash in test3
	// (0xc0000005 in json::Value::operator[] after moving the core slider in undervolt mode and pressing Apply).
	const json::Value d = s.gpuJ;
	auto reload = [&]() { s.gpuJ = bridge::Gpu(); };
	bool loaded = d["loaded"].Bool();
	int oc = d["oc"].Int();
	bool busy = s.gpuJob.Running();
	double now = app::Now();
	const json::Value uv = d["uv"];
	bool uvLive = uv["show"].Bool() && uv["available"].Bool();
	if (!s.gpuUvDirty) s.gpuUvLimit = uv["limit"].Int() > 0 ? std::to_string(uv["limit"].Int()) : std::string();
	if (loaded && d["flag_open"].Bool() && now - s.gpuTempAt > 1.0)
	{
		s.gpuTempAt = now;
#ifndef DOS_UI_SHOT
		if (!s.gpuTempJob.Running()) s.gpuTempJob.Start(bridge::StartGet("gpu_temp"));
		if (uvLive && !s.gpuLiveJob.Running()) s.gpuLiveJob.Start(bridge::StartGet("gpu_live"));
#endif
	}
	if (s.gpuTempJob.Poll(jr))
	{
		int t = jr["value"].Int();
		s.gpuTemp = t > 0 ? std::to_string(t) + " \xC2\xB0" "C" : std::string("\xE2\x80\x94");
	}
	if (s.gpuLiveJob.Poll(jr))
	{
		s.gpuLive = jr;
		// a confirmation or a driver reset changed the mode: read the window again
		int64_t rev = (int64_t)s.gpuLive["rev"].Num();
		if (s.gpuRev >= 0 && rev != s.gpuRev && !busy) s.gpuJob.Start(bridge::GpuRead());
		s.gpuRev = rev;
	}
	// the typed limit goes to the core before a write (the core clamps it to the card's range)
	auto sendLimit = [&]() {
		if (!s.gpuUvDirty) return;
		bridge::GpuUvLimit(std::atoi(s.gpuUvLimit.c_str()));
		s.gpuUvDirty = false;
	};
	// 2.1.1-test3: a curve write on a card for the first time shows the planned curve and asks (default No)
	auto uvAsk = [&]() -> bool {
		sendLimit();
		json::Value q = bridge::GpuUvCheck();
		if (!q["ask"].IsStr()) return true;
		if (!pagesb::AskYesNo(q["ask"].Str(), q["title"].Str())) return false;
		bridge::GpuUvConfirm();
		return true;
	};
	float leftW = std::round(ui::S(300)), rightW = std::round(ui::S(320));
	if (r.GetWidth() < ui::S(980))
	{
		leftW = std::round(r.GetWidth() * 0.29f);
		rightW = std::round(r.GetWidth() * 0.29f);
	}
	float xs[4] = {r.Min.x, r.Min.x + leftW, r.Max.x - rightW, r.Max.x};
	auto head = [](const std::string& label, bool first) {
		if (first) ui::Lbl(label, "Dim", ui::Thick(0, 0, 0, 12));
		else Sec(label);
	};
	for (int c = 0; c < 3; c++)
	{
		ImRect col(ImVec2(xs[c], r.Min.y), ImVec2(xs[c + 1], r.Max.y));
		if (c) dl->AddRectFilled(col.Min, ImVec2(col.Min.x + line, col.Max.y), ui::C("Line"));
		ImGui::SetCursorScreenPos(col.Min);
		ImGui::PushID(100 + c);
		ImGui::BeginChild("##gpucol", col.GetSize(), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
		ImGui::SetCursorPos(ui::S(24, 20));   // window-local, so the column scrolls
		{
			ui::Box box(col.Min.x + ui::S(24), col.Max.x - ui::S(24));
			ImDrawList* cd = ImGui::GetWindowDrawList();
			if (!loaded)
			{
				if (c == 1) ui::Text(busy ? L::T("Reading the hardware…") : L::T("No graphics card was found."), 12, "Dim", false, true);
			}
			else if (c == 0)
			{
				// ---------------------------------------------------- profiles
				head(L::T("Profiles"), true);
				const auto& profiles = d["profiles"].Arr();
				if (oc != 3) ui::Text(L::T("Profiles appear when overclocking is available."), 11.5f, "Dim", false, true);
				else if (profiles.empty()) ui::Text(L::T("No profiles yet."), 11.5f, "Dim", false, true);
				int n = 0;
				std::string pick;
				bool picked = false;
				for (const json::Value& pr : profiles)
				{
					if (oc != 3) break;
					ImGui::PushID(n);
					ImRect row = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(48))));
					bool hov = false, sel = pr["selected"].Bool();
					if (Hit("##prow", row, &hov))
					{
						pick = pr["name"].Str();
						picked = true;
					}
					if (hov && !sel) cd->AddRectFilled(ImVec2(row.Min.x - ui::S(8), row.Min.y), ImVec2(row.Max.x + ui::S(8), row.Max.y), ui::C("Panel2"));
					if (sel) cd->AddRectFilled(ImVec2(col.Min.x, row.Min.y), ImVec2(col.Min.x + ui::S(2), row.Max.y), ui::C("Strong"));
					ui::LblAt(cd, ImVec2(row.Min.x, row.Min.y + ui::S(19)), Pad(++n), ui::C("Faint"), 10, 0.04f, ui::Weight::Normal);
					float tagW = 0;
					if (pr["at_start"].Bool())
					{
						std::string tg = L::T("At start");
						ImVec2 ts = ui::LblSize(tg, 8, 0.1f);
						tagW = ts.x + ui::S(18);
						ImRect tr(ImVec2(row.Max.x - tagW, row.GetCenter().y - ui::S(8)), ImVec2(row.Max.x, row.GetCenter().y + ui::S(8)));
						ui::DrawBorder(cd, tr, 0, ui::C("Line2"), 1, 2);
						cd->AddRectFilled(ImVec2(tr.Min.x + ui::S(5), tr.GetCenter().y - ui::S(2)), ImVec2(tr.Min.x + ui::S(9), tr.GetCenter().y + ui::S(2)), ui::C("Accent"));
						ui::LblAt(cd, ImVec2(tr.Min.x + ui::S(13), tr.GetCenter().y - ts.y / 2), tg, ui::C("Strong"), 8, 0.1f);
						tagW += ui::S(8);
					}
					float nx = row.Min.x + ui::S(30), nw = row.Max.x - nx - tagW;
					ui::TextFit(cd, ImVec2(nx, row.Min.y + ui::S(8)), ui::Face::Ui, ui::Weight::Medium, 13, ui::C("Strong"), pr["name"].Str(), nw, ImGui::GetID("##pn"));
					ui::LblAt(cd, ImVec2(nx, row.Min.y + ui::S(29)), pr["core"].Str() + " \xC2\xB7 " + pr["mem"].Str() + " \xC2\xB7 " + pr["last"].Str(), ui::C("Dim"), 10, 0.04f, ui::Weight::Normal, nw);
					cd->AddRectFilled(ImVec2(row.Min.x, row.Max.y - line), row.Max, ui::C("Hair"));
					ImGui::PopID();
				}
				if (picked)
				{
					bridge::GpuSelect(pick);
					reload();
					s.gpuNewName = s.gpuJ["selected"].Str();
					s.gpuRename = false;
				}
				if (oc == 3)
				{
					const json::Value& a = d["actions"];
					std::string sel = d["selected"].Str();
					if (a.IsObj())
					{
						if (BlockBtn(L::T("Load into sliders") + "##pload", false, !busy, 14))
						{
							bridge::GpuProfileLoad();
							reload();
						}
						{
							ui::ButtonStyle b = ui::BtnStyle(0);
							b.width = -1;
							b.height = 32;
							b.margin = ui::Thick(0, 8, 0, 0);
							b.enabled = !busy && !uv["on"].Bool();
							ui::Primary(b, true);
							if (ui::ConfirmBtn("papply", L::T("Apply the profile"), b, sel)) s.gpuJob.Start(bridge::GpuApply(sel));
						}
						if (BlockBtn((s.gpuRename ? L::T("Cancel") : L::T("Rename")) + "##pren", false)) s.gpuRename = !s.gpuRename;
						if (s.gpuRename)
						{
							ui::Input("##rename", s.gpuNewName, ui::AvailW() / ui::Dpi(), ui::Thick(0, 8, 0, 0), 60);
							if (BlockBtn(L::T("Save the name") + "##prenok", false, !s.gpuNewName.empty()))
							{
								if (bridge::GpuProfileRename(s.gpuNewName)["ok"].Bool())
								{
									reload();
									s.gpuRename = false;
								}
							}
						}
						{
							ui::ButtonStyle b = ui::BtnStyle(0);
							b.width = -1;
							b.height = 32;
							b.margin = ui::Thick(0, 8, 0, 0);
							if (ui::ConfirmBtn("pdelete", L::T("Delete the profile"), b, sel))
							{
								bridge::GpuProfileDelete();
								reload();
							}
						}
					}
					head(L::T("New profile"), false);
					ui::Text(L::T("Saves the sliders as they are now."), 11.5f, "Dim", false, true, ui::Thick(0, 0, 0, 8));
					ui::Input("##newprofile", s.gpuName, ui::AvailW() / ui::Dpi(), ui::Thick(0), 60);
					if (BlockBtn(L::T("Save as a profile") + "##psave", false, !s.gpuName.empty()))
					{
						if (bridge::GpuProfileSave(s.gpuName)["ok"].Bool())
						{
							reload();
							s.gpuName.clear();
						}
					}
					if (a.IsObj())
					{
						head(L::T("Start"), false);
						bool at = false;
						for (const json::Value& pr : profiles)
							if (pr["selected"].Bool()) at = pr["at_start"].Bool();
						ImRect row = CtlRow(L::T("Apply at the start of Toolbox"), 40);
						if (SwitchAt(row, "##atstart", at))
						{
							json::Value res = bridge::GpuProfileAtStart(false);
							if (res["ask"].IsStr())
							{
								bool yes = pagesb::AskYesNo(res["ask"].Str(), res["title"].Str());
								yes ? bridge::GpuProfileAtStart(true) : bridge::GpuProfileAtStart(false, true);
							}
							reload();
						}
						std::string nt = a["note"].Str();
						if (!nt.empty()) ui::Text(nt, 11.5f, a["note_warn"].Bool() ? "Warn" : "Dim", false, true, ui::Thick(0, 4, 0, 0));
					}
					NoteBox(L::T("After a crash of Windows the profile is not applied by itself. Values Windows crashed on are marked and ask for a confirmation."));
				}
			}
			else if (c == 1)
			{
				// ---------------------------------------------------- offsets
				head(L::T("Offsets from the factory values"), true);
				if (oc != 3) ui::Text(d["oc_text"].Str(), 12, oc == 2 ? "Warn" : "Text", false, true);
				else
				{
					std::string skipped = d["skipped"].Str();
					if (!skipped.empty())
					{
						ui::Text(skipped, 12, "Warn", false, true, ui::Thick(0, 0, 0, 4));
						if (BlockBtn(L::T("Understood") + "##skipped", false, true, 4))
						{
							bridge::GpuSkippedOk();
							reload();
						}
						ui::Space(12);
					}
					int si = 0;
					bool moved = false;
					for (const json::Value& it : d["items"].Arr())
					{
						const json::Value& sl = it["slider"];
						if (!sl.IsObj())
						{
							ui::Text(it["note"].Str(), 11.5f, "Dim", false, true, ui::Thick(0, 6, 0, 6));
							continue;
						}
						ImGui::PushID(si++);
						std::string key = sl["key"].Str();
						int mn = sl["min"].Int(), mx = sl["max"].Int(), st = std::max(1, sl["step"].Int(1)), v = sl["value"].Int();
						int want = v;
						float w = ui::AvailW();
						// the name, the allowed range, the stepper
						ImRect hd = ui::Place(ImVec2(w, std::round(ui::S(28))), ui::Thick(0, 8, 0, 0));
						float stepW = ui::S(26), valW = ui::S(108), g = ui::S(6);
						float sx = hd.Max.x - (stepW * 2 + valW + g * 2);
						ImRect nr = ui::TextFit(cd, ImVec2(hd.Min.x, hd.GetCenter().y - ui::FontPx(ui::Face::Ui, 14) / 2), ui::Face::Ui, ui::Weight::Medium, 14, ui::C("Strong"), sl["label"].Str(), sx - hd.Min.x - ui::S(110), ImGui::GetID("##sn"));
						ui::LblAt(cd, ImVec2(nr.Max.x + ui::S(10), hd.GetCenter().y - ui::S(4)), sl["span"].Str() + " " + sl["unit"].Str(), ui::C("Dim"), 9, 0.06f, ui::Weight::Normal, std::max(0.0f, sx - nr.Max.x - ui::S(18)));
						ImRect bm(ImVec2(sx, hd.Min.y + ui::S(1)), ImVec2(sx + stepW, hd.Min.y + ui::S(27)));
						ImRect bv(ImVec2(bm.Max.x + g, bm.Min.y), ImVec2(bm.Max.x + g + valW, bm.Max.y));
						ImRect bp(ImVec2(bv.Max.x + g, bm.Min.y), ImVec2(bv.Max.x + g + stepW, bm.Max.y));
						bool hm = false, hp = false;
						if (Hit("##minus", bm, &hm)) want = v - st;
						if (Hit("##plus", bp, &hp)) want = v + st;
						ui::DrawBorder(cd, bm, hm ? ui::C("Pop") : 0, ui::C("Line2"), 1, ui::S(ui::RadiusSm));
						ui::DrawBorder(cd, bp, hp ? ui::C("Pop") : 0, ui::C("Line2"), 1, ui::S(ui::RadiusSm));
						ui::DrawBorder(cd, bv, ui::C("Well"), ui::C("Line2"), 1, ui::S(ui::RadiusSm));
						float k = ui::S(4);
						cd->AddLine(bm.GetCenter() - ImVec2(k, 0), bm.GetCenter() + ImVec2(k, 0), ui::C("Text"), ui::S(1.4f));
						cd->AddLine(bp.GetCenter() - ImVec2(k, 0), bp.GetCenter() + ImVec2(k, 0), ui::C("Text"), ui::S(1.4f));
						cd->AddLine(bp.GetCenter() - ImVec2(0, k), bp.GetCenter() + ImVec2(0, k), ui::C("Text"), ui::S(1.4f));
						std::string vt = sl["value_text"].Str() + " " + sl["unit"].Str();
						ImVec2 vs = ui::Measure(ui::Face::Mono, ui::Weight::Normal, 12, vt);
						ui::TextAt(cd, ImVec2(std::round(bv.GetCenter().x - vs.x / 2), std::round(bv.GetCenter().y - vs.y / 2)), ui::Face::Mono, ui::Weight::Normal, 12, ui::C("Strong"), vt);
						// the track: the zero mark, the fill from zero, the mark of what is on the card, the knob
						ImRect tr = ui::Place(ImVec2(w, std::round(ui::S(26))), ui::Thick(0, 8, 0, 0));
						ImVec2 after = ImGui::GetCursorScreenPos();
						ImGui::SetCursorScreenPos(tr.Min);
						ImGui::InvisibleButton("##trk", tr.GetSize());
						bool act = ImGui::IsItemActive(), hovT = ImGui::IsItemHovered();
						ImGui::SetCursorScreenPos(after);
						auto xOf = [&](int val) { return tr.Min.x + (mx > mn ? (float)(val - mn) / (float)(mx - mn) : 0.0f) * tr.GetWidth(); };
						if (act && mx > mn)
						{
							float f = std::clamp((ImGui::GetIO().MousePos.x - tr.Min.x) / tr.GetWidth(), 0.0f, 1.0f);
							want = mn + (int)std::lround(f * (float)(mx - mn) / (float)st) * st;
						}
						if (hovT || act) ImGui::SetMouseCursor(ImGuiMouseCursor_ResizeEW);
						float cy = std::round(tr.Min.y + ui::S(13));
						cd->AddRectFilled(ImVec2(tr.Min.x, cy - line), ImVec2(tr.Max.x, cy + line), ui::C("T5"));
						int zero = std::clamp(0, mn, mx);
						float zx = std::round(xOf(zero)), kx = std::round(xOf(v));
						cd->AddRectFilled(ImVec2(zx, cy - ui::S(6)), ImVec2(zx + line, cy + ui::S(6)), ui::C("Edge"));
						cd->AddRectFilled(ImVec2(std::min(zx, kx), cy - line), ImVec2(std::max(zx, kx), cy + line), ui::C("Strong"));
						if (!sl["applied"].IsNull())
						{
							float ax = std::round(xOf(std::clamp(sl["applied"].Int(), mn, mx)));
							cd->AddTriangleFilled(ImVec2(ax - ui::S(4), cy - ui::S(12)), ImVec2(ax + ui::S(4), cy - ui::S(12)), ImVec2(ax, cy - ui::S(7)), ui::C("Accent"));
						}
						cd->AddRectFilled(ImVec2(kx - ui::S(6), cy - ui::S(8)), ImVec2(kx + ui::S(6), cy + ui::S(8)), ui::C(act || hovT ? "Strong" : "Text"), ui::S(2));
						ImRect sc = ui::Place(ImVec2(w, std::round(ui::S(14))));
						ui::LblAt(cd, sc.Min, sl["lo"].Str(), ui::C("Faint"), 9, 0.06f, ui::Weight::Normal);
						ImVec2 hs = ui::LblSize(sl["hi"].Str(), 9, 0.06f);
						ui::LblAt(cd, ImVec2(sc.Max.x - hs.x, sc.Min.y), sl["hi"].Str(), ui::C("Faint"), 9, 0.06f, ui::Weight::Normal);
						ui::Text(sl["hint"].Str(), 11.5f, "Dim", false, true, ui::Thick(0, 6, 0, 10));
						// 2.1.1-test6: the memory slider above +1000 MHz asks for small steps (compared as you drag)
						if (sl["warn"].IsStr() && v > sl["warn_above"].Int()) ui::Text(sl["warn"].Str(), 11.5f, "Warn", false, true, ui::Thick(0, 0, 0, 10));
						ImRect hl = ui::Place(ImVec2(w, line));
						cd->AddRectFilled(hl.Min, hl.Max, ui::C("Hair"));
						want = std::clamp(want, mn, mx);
						if (want != v && !busy)
						{
							bridge::GpuSet(key.c_str(), want);
							moved = true;
						}
						ImGui::PopID();
					}
					if (moved) reload();
					if (!d["amd_note"].Str().empty()) ui::Text(d["amd_note"].Str(), 11.5f, "Dim", false, true, ui::Thick(0, 10, 0, 0));
					// ------------------------------------------------ the undervolt mode (NVIDIA, 2.1.1-test2)
					if (uv["show"].Bool())
					{
						Sec(L::T("Undervolt"));
						bool avail = uv["available"].Bool(), on = uv["on"].Bool();
						ImRect row = CtlRow(L::T("Undervolt mode"), 40);
						// 2.1.1-test3: no limit, no switching on (the card's highest clock is never taken by itself)
						// 2.1.1-test4: the switch is always clickable on a supported card; with an empty limit it does not
						// write anything, the field gets the focus and a red line asks for the number (the core also
						// refuses a write without a limit)
						if (SwitchAt(row, "##uvmode", on, avail && !busy))
						{
							if (!on && s.gpuUvLimit.empty())
							{
								s.gpuUvNeedLimit = true;
								s.gpuUvFocus = true;
							}
							else
							{
								sendLimit();
								if (on || uvAsk()) s.gpuJob.Start(bridge::GpuUvSwitch(!on));
							}
						}
						if (!s.gpuUvLimit.empty()) s.gpuUvNeedLimit = false;
						if (!avail) ui::Text(uv["why"].Str(), 11.5f, "Warn", false, true, ui::Thick(0, 4, 0, 0));
						else
						{
							row = CtlRow(L::T("Clock limit, MHz"), 110);
							{
								ImVec2 save = ImGui::GetCursorScreenPos();
								float iw = ui::S(110);
								ImGui::SetCursorScreenPos(ImVec2(std::round(row.Max.x - iw), std::round(row.GetCenter().y - ui::S(15))));
								{
									ui::Box bx(row.Max.x - iw, row.Max.x);
									if (s.gpuUvFocus)
									{
										ImGui::SetKeyboardFocusHere();
										s.gpuUvFocus = false;
									}
									if (ui::Input("##uvlimit", s.gpuUvLimit, 110, ui::Thick(0), 5))
									{
										s.gpuUvLimit.erase(std::remove_if(s.gpuUvLimit.begin(), s.gpuUvLimit.end(), [](char ch) { return ch < '0' || ch > '9'; }), s.gpuUvLimit.end());
										s.gpuUvDirty = true;
									}
								}
								ImGui::SetCursorScreenPos(save);
							}
							if (s.gpuUvNeedLimit) ui::Text(L::T("Enter the clock limit first"), 11.5f, "Error", false, true, ui::Thick(0, 2, 0, 0));
							ui::Text(uv["limit_hint"].Str(), 11.5f, "Dim", false, true, ui::Thick(0, 2, 0, 0));
							int typed = std::atoi(s.gpuUvLimit.c_str()), seenMax = uv["seen_max"].Int();
							if (seenMax > 0 && typed > seenMax) ui::Text(uv["oc_warn"].Str(), 11.5f, "Warn", false, true, ui::Thick(0, 4, 0, 0));
							ui::Text(uv["explain"].Str(), 11.5f, "Text", false, true, ui::Thick(0, 8, 0, 0));
							if (!uv["state"].Str().empty()) ui::Text(uv["state"].Str(), 11.5f, uv["lost"].Bool() || !uv["skipped"].Str().empty() ? "Error" : "Accent", false, true, ui::Thick(0, 8, 0, 0));
							if (uv["can_reapply"].Bool() && BlockBtn(L::T("Apply the confirmed values again") + "##uvagain", false, !busy, 8)) s.gpuJob.Start(bridge::GpuUvReapply());
							ui::Text(uv["curve"].Str(), 11.5f, uv["curve_ok"].Bool() ? "Dim" : "Warn", false, true, ui::Thick(0, 8, 0, 0));
							if (uv["curve_ok"].Bool() && BlockBtn(L::T("Show the curve (read only)") + "##uvdump", false, !busy, 8)) bridge::GpuUvDump();
						}
					}
					{
						ui::ButtonStyle b = ui::BtnStyle(0);
						b.width = -1;
						b.height = 34;
						b.margin = ui::Thick(0, 16, 0, 0);
						b.enabled = !busy && !(uv["on"].Bool() && s.gpuUvLimit.empty());
						ui::Primary(b, true);
						if (ui::ConfirmBtn("apply", busy ? L::T("Writing…") : L::T("Apply"), b))
						{
							if (!uv["on"].Bool() || uvAsk()) s.gpuJob.Start(bridge::GpuApply(""));
						}
						if (BlockBtn(L::T("Reset to stock") + "##reset", false, !busy)) s.gpuJob.Start(bridge::GpuReset());
					}
					ui::Text(d["risk"].Str(), 11.5f, "Warn", false, true, ui::Thick(0, 12, 0, 0));
					if (uvLive) NoteBox(uv["safety"].Str());
					NoteBox(L::T("Only Apply, the undervolt switch and Reset to stock write to the card. After Apply the values are read back from the card. Fans and memory timings are never touched."));
				}
			}
			else
			{
				// ---------------------------------------------------- the card now
				head(L::T("The card now"), true);
				std::vector<std::pair<std::string, std::string>> pair;
				for (const json::Value& t : d["tiles"].Arr())
				{
					std::string val = t["temp"].Bool() ? s.gpuTemp : t["value"].Str() + (t["unit"].Str().empty() ? "" : " " + t["unit"].Str());
					pair.emplace_back(t["caption"].Str(), val);
					if (pair.size() == 2)
					{
						Stats(pair);
						pair.clear();
					}
				}
				if (!pair.empty()) Stats(pair);
				if (uvLive && s.gpuLive["ok"].Bool())
				{
					// the live readout (NVML, every second): the clock, the power, the load and Toolbox's clock limit
					head(L::T("Live"), false);
					Stats({{L::T("Clock"), s.gpuLive["clock"].Str()}, {L::T("Power draw"), s.gpuLive["power"].Str()}});
					Stats({{L::T("Temperature"), s.gpuLive["temp"].Str()}, {L::T("Load"), s.gpuLive["load"].Str()}});
					ui::Space(6);
					MetaRow(L::T("Clock limit"), s.gpuLive["lock"].Str());
				}
				head(L::T("Facts"), false);
				for (const json::Value& g : d["gpus"].Arr())
				{
					MetaRow(L::T("Card"), g["name"].Str());
					MetaRow(L::T("Driver"), g["driver"].Str());
				}
				if (!d["now_text"].Str().empty()) ui::Text(d["now_text"].Str(), 11.5f, "Text", false, true, ui::Thick(0, 10, 0, 0));
				if (!d["limits"].Str().empty()) ui::Text(d["limits"].Str(), 11.5f, "Dim", false, true, ui::Thick(0, 8, 0, 0));
				if (!d["stay"].Str().empty()) NoteBox(d["stay"].Str());
				int gi = 0;
				for (const json::Value& g : d["gpus"].Arr())
				{
					ImGui::PushID(gi++);
					if (g["nv_link"].Bool() && BlockBtn(L::T("NVCleanstall (official page)") + "##nv", false, true, 12)) bridge::OpenLink("https://www.techpowerup.com/download/techpowerup-nvcleanstall/");
					std::string maker = g["maker_url"].Str();
					if (!maker.empty() && BlockBtn(L::T("Drivers on the maker's site") + "##maker", false)) bridge::OpenLink(maker);
					ImGui::PopID();
				}
			}
			ui::Space(20);
		}
		ImGui::EndChild();
		ImGui::PopID();
	}
}

// ================================================================ the NVIDIA driver tool (2.1.0)
// The driver's 3D settings like NVIDIA Profile Inspector (core: gpu/nv_drs.rs): the profile at the top ("For"), the
// sections at the left with .nip import/export, the settings with a plain description under each name in the middle.
// Changes wait in the combos until Apply; Apply shows every change first. The original values go to a backup first.

namespace {

std::string NvKey(const json::Value& st)
{
	return st["set"].Bool() && st["value"].IsNum() ? std::to_string((int64_t)st["value"].Num()) : std::string();
}

void NvLoad(ToolsState& s, const json::Value& j)
{
	s.nvJ = j;
	s.nvCombo.clear();
	s.nvOrig.clear();
	std::vector<ui::Opt> fo;
	for (const json::Value& t : j["targets"].Arr()) fo.emplace_back(t["key"].Str(), t["label"].Str());
	if (fo.empty()) fo.emplace_back("base", L::T("All games (global profile)"));
	s.nvFor = ui::Combo(230, fo);
	s.nvFor.height = 30;
	if (!s.nvFor.Select(s.nvTarget)) s.nvFor.Select("base");
	for (const json::Value& st : j["settings"].Arr())
	{
		std::vector<ui::Opt> o;
		// as in Inspector: not set here shows what the driver uses instead (the global profile's value or its default)
		std::string inh = st["inherited"].Str();
		o.emplace_back("", inh.empty() ? L::T("Driver default") : (st["from"].Str() == "global" ? L::F("Global: {0}", {inh}) : L::F("Driver: {0}", {inh})));
		std::string cur = NvKey(st);
		bool found = cur.empty();
		for (const json::Value& v : st["values"].Arr())
		{
			std::string k = std::to_string((int64_t)v["v"].Num());
			if (k == cur) found = true;
			o.emplace_back(k, v["label"].Str());
		}
		if (!found) o.emplace_back(cur, st["label"].Str());
		ui::Combo c(200, o);
		c.height = 28;
		c.margin = ui::Thick(0);
		c.enabled = st["editable"].Bool() && o.size() > 1;
		c.Select(cur);
		s.nvCombo.push_back(c);
		s.nvOrig.push_back(cur);
	}
}

/// The Windows Open dialog for one .nip file; "" when cancelled. UTF-8 full path.
std::string NvPickNip() { return PickOpenFile(L"NVIDIA Profile Inspector (*.nip)", L"*.nip", L"nip", L::T("Choose a .nip file")); }

int NvLevelOf(const std::string& lv) { return lv == "basic" ? 0 : lv == "advanced" ? 1 : 2; }

std::string NvLevelName(const std::string& lv) { return lv == "basic" ? L::T("basic") : lv == "advanced" ? L::T("advanced") : L::T("service"); }

/// A small rounded tag ("BASIC") after a name.
float NvTag(ImDrawList* dl, ImVec2 p, const std::string& t)
{
	ImVec2 ts = ui::LblSize(t, 8.5f, 0.1f);
	ImRect r(p, ImVec2(p.x + ts.x + ui::S(10), p.y + ui::S(16)));
	ui::DrawBorder(dl, r, 0, ui::C("Line2"), 1, 3);
	ui::LblAt(dl, ImVec2(r.Min.x + ui::S(5), r.GetCenter().y - ts.y / 2), t, ui::C("Faint"), 8.5f, 0.1f, ui::Weight::Normal);
	return r.GetWidth();
}

/// A chip of the level filter; true on a click.
bool NvChip(ImDrawList* dl, ImVec2 p, const std::string& t, bool on, float* w)
{
	ImVec2 ts = ui::LblSize(t, 9.5f, 0.1f);
	ImRect r(p, ImVec2(p.x + ts.x + ui::S(22), p.y + ui::S(26)));
	bool hov = false;
	bool c = Hit(t.c_str(), r, &hov);
	ui::DrawBorder(dl, r, on ? ui::C("Accent") : hov ? ui::C("Pop") : 0, on ? ui::C("Accent") : ui::C("Line2"), 1, 13);
	ui::LblAt(dl, ImVec2(r.Min.x + ui::S(11), r.GetCenter().y - ts.y / 2), t, ui::C(on ? "Ink" : "Dim"), 9.5f, 0.1f, ui::Weight::Normal);
	*w = r.GetWidth();
	return c;
}

} // namespace

void Shell::DrawNvWindow(ImRect r)
{
	ToolsState& s = TS(tools_);
	ImDrawList* dl = ImGui::GetWindowDrawList();
	float line = std::max(1.0f, std::round(ui::S(1)));
	json::Value jr;
	auto reload = [&]() { s.nvJob.Start(bridge::NvdRead(s.nvTarget)); };
	if (!s.nvAsked)
	{
		s.nvAsked = true;
		s.nvOverlay = 0;
		reload();
	}
	if (s.nvJob.Poll(jr))
	{
		NvLoad(s, jr);
#ifdef DOS_UI_SHOT
		// screenshots only: DOS_SHOT_NVOV=1 changes the first setting and opens the Apply confirmation
		if (getenv("DOS_SHOT_NVOV") && !s.nvCombo.empty() && s.nvCombo[0].Items().size() > 1)
		{
			s.nvCombo[0].SetIndex(1);
			s.nvOverlay = 1;
		}
#endif
	}
	if (s.nvAct.Poll(jr))
	{
		s.nvNoteErr = !jr["ok"].Bool();
		if (s.nvNoteErr) s.nvNote = jr["error"].Str();
		else if (jr["file"].IsStr()) s.nvNote = L::F("Saved to {0}", {jr["file"].Str()});
		else if (jr["restored"].IsNum()) s.nvNote = L::F("{0} settings put back", {std::to_string(jr["restored"].Int())});
		else
		{
			s.nvNote = L::F("{0} settings written and read back", {std::to_string(jr["written"].Int())});
			if (!jr["unknown"].Str().empty()) s.nvNote += "\n" + jr["unknown"].Str();
		}
		s.nvOverlay = 0;
		reload();
	}
	if (s.nvPrev.Poll(jr))
	{
		s.nvPrevJ = jr;
		s.nvOverlay = 3;
	}
	const json::Value d = s.nvJ;   // 2.1.1-test4: a copy (shared storage) so a reload mid-frame cannot free what d points into
	bool busy = s.nvJob.Running() || s.nvAct.Running() || s.nvPrev.Running();
	if (d.IsNull() || (!d["ok"].Bool() && !busy))
	{
		ImGui::SetCursorScreenPos(ImVec2(r.Min.x + ui::S(24), r.Min.y + ui::S(24)));
		ui::Box bx(r.Min.x + ui::S(24), r.Max.x - ui::S(24));
		if (d.IsNull()) ui::Text(L::T("Reading the driver settings…"), 12, "Dim", false, true);
		else
		{
			ui::Text(d["error"].Str(), 13, "Warn", false, true);
			ui::Text(L::T("This tool works with NVIDIA graphics cards and their driver only."), 12, "Dim", false, true, ui::Thick(0, 8, 0, 0));
		}
		return;
	}
	// the pending changes
	const auto& sets = d["settings"].Arr();
	std::vector<int> pend;
	for (int i = 0; i < (int)sets.size() && i < (int)s.nvCombo.size(); i++)
		if (s.nvCombo[(size_t)i].Key() != s.nvOrig[(size_t)i]) pend.push_back(i);
	int backup = d["backup_count"].Int();

	// ---------------------------------------------------------------- the bar: For, the counts, the buttons
	float barH = std::round(ui::S(56));
	ImRect bar(r.Min, ImVec2(r.Max.x, r.Min.y + barH));
	dl->AddRectFilled(ImVec2(bar.Min.x, bar.Max.y - line), bar.Max, ui::C("Line"));
	{
		float x = bar.Min.x + ui::S(24), cy = bar.GetCenter().y;
		ImVec2 fs = ui::LblSize(L::T("For"), 10, 0.12f);
		ui::LblAt(dl, ImVec2(x, cy - fs.y / 2), L::T("For"), ui::C("Dim"), 10, 0.12f, ui::Weight::Normal);
		x += fs.x + ui::S(10);
		ImGui::SetCursorScreenPos(ImVec2(x, cy - ui::S(15)));
		{
			ui::Box bx(x, x + ui::S(230));
			s.nvFor.enabled = !busy && pend.empty();
			if (s.nvFor.Draw("##nvfor"))
			{
				s.nvTarget = s.nvFor.Key();
				s.nvNote.clear();
				reload();
			}
		}
		x += ui::S(244);
		std::string info = L::F("Changed: {0}", {std::to_string(pend.size())}) + " \xC2\xB7 " + L::F("In the backup: {0}", {std::to_string(backup)});
		if (!d["driver"].Str().empty()) info += " \xC2\xB7 " + L::T("Driver") + " " + d["driver"].Str();
		ui::LblAt(dl, ImVec2(x, cy - ui::S(5)), info, ui::C("Dim"), 9.5f, 0.1f, ui::Weight::Normal, std::max(0.0f, bar.Max.x - x - ui::S(380)));
		float bx1 = bar.Max.x - ui::S(24);
		ui::ButtonStyle ap = ui::BtnStyle(0);
		ap.width = 190;
		ap.height = 32;
		ap.margin = ui::Thick(0);
		ap.enabled = !pend.empty() && !busy;
		ui::Primary(ap, true);
		ImGui::SetCursorScreenPos(ImVec2(bx1 - ui::S(190), cy - ui::S(16)));
		{
			ui::Box bx(bx1 - ui::S(190), bx1);
			if (ui::Button(L::F("Apply changes: {0}", {std::to_string(pend.size())}) + "##nvapply", ap)) s.nvOverlay = 1;
		}
		ui::ButtonStyle rb = ui::BtnStyle(0);
		rb.width = 160;
		rb.height = 32;
		rb.margin = ui::Thick(0);
		rb.enabled = backup > 0 && !busy;
		ImGui::SetCursorScreenPos(ImVec2(bx1 - ui::S(360), cy - ui::S(16)));
		{
			ui::Box bx(bx1 - ui::S(360), bx1 - ui::S(200));
			if (ui::ConfirmBtn("nvrestore", L::T("Restore backup"), rb)) s.nvAct.Start(bridge::NvdRestore());
		}
	}
	ImRect body(ImVec2(r.Min.x, bar.Max.y), r.Max);

	// ---------------------------------------------------------------- overlays: confirm Apply, the import preview
	if (s.nvOverlay == 1 || s.nvOverlay == 3)
	{
		float w = std::min(ui::S(760), body.GetWidth() - ui::S(48));
		float x0 = std::round(body.GetCenter().x - w / 2);
		ImGui::SetCursorScreenPos(ImVec2(x0, body.Min.y + ui::S(24)));
		ImGui::BeginChild("##nvov", ImVec2(w, body.GetHeight() - ui::S(40)), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
		ImDrawList* od = ImGui::GetWindowDrawList();
		{
		ui::Box bx(x0, x0 + w - ui::S(14));   // closed before EndChild (its group must end inside the child)
		bool imp = s.nvOverlay == 3;
		const json::Value& p = s.nvPrevJ;
		ui::Lbl(imp ? L::T("Import a profile") : L::T("Confirm"), "Dim", ui::Thick(0, 0, 0, 8));
		ui::TextStyle h;
		h.size = 20;
		h.weight = ui::Weight::Medium;
		h.brush = "Strong";
		h.wrap = true;
		std::string forLabel = s.nvFor.Index() >= 0 ? s.nvFor.Items()[(size_t)s.nvFor.Index()].Label : s.nvTarget;
		ui::TextEx(imp ? p["name"].Str() : L::F("Write the changes ({0}) to the profile {1}?", {std::to_string(pend.size()), forLabel}), h);
		if (imp && !p["ok"].Bool())
		{
			ui::Text(p["error"].Str(), 13, "Warn", false, true, ui::Thick(0, 8, 0, 0));
		}
		else
		{
			if (imp)
				ui::Text(L::F("In the file: {0} settings in {1} profiles. Not known to Toolbox: {2} (written as they are). Left out: {3}. Changes: {4}.",
				             {std::to_string(p["total"].Int()), std::to_string(p["profiles"].Int()), std::to_string(p["unknown"].Int()), std::to_string(p["skipped"].Int()), std::to_string(p["changes"].Int())}),
				    12.5f, "Text", false, true, ui::Thick(0, 6, 0, 10));
			if (imp)
				for (const json::Value& nt : p["notes"].Arr()) ui::Text(nt.Str(), 12, "Warn", false, true, ui::Thick(0, 0, 0, 8));
			if (!imp)
				ui::Text(L::T("Games pick the new values up the next time they start."), 12.5f, "Text", false, true, ui::Thick(0, 6, 0, 10));
			float cw = ui::AvailW();
			auto rowOut = [&](const std::string& prof, const std::string& name, const std::string& now, const std::string& nw) {
				ImRect rr = ui::Place(ImVec2(cw, std::round(ui::S(32))));
				float y = rr.GetCenter().y - ui::FontPx(ui::Face::Ui, 13) / 2;
				float px = rr.Min.x;
				if (!prof.empty())
				{
					ui::TextFit(od, ImVec2(px, y + ui::S(2)), ui::Face::Mono, ui::Weight::Normal, 11, ui::C("Dim"), prof, ui::S(110), ImGui::GetID(("##p" + name + prof).c_str()));
					px += ui::S(120);
				}
				float nameW = cw - (px - rr.Min.x) - ui::S(370);
				ui::TextFit(od, ImVec2(px, y), ui::Face::Ui, ui::Weight::Normal, 13, ui::C("Strong"), name, nameW, ImGui::GetID(("##n" + name + prof).c_str()));
				float vx = rr.Max.x - ui::S(360);
				ui::TextFit(od, ImVec2(vx, y + ui::S(2)), ui::Face::Mono, ui::Weight::Normal, 11.5f, ui::C("Dim"), now, ui::S(160), ImGui::GetID(("##o" + name + prof).c_str()));
				ui::TextAt(od, ImVec2(vx + ui::S(168), y + ui::S(2)), ui::Face::Mono, ui::Weight::Normal, 11.5f, ui::C("Dim"), "\xE2\x86\x92");
				ui::TextFit(od, ImVec2(vx + ui::S(190), y + ui::S(2)), ui::Face::Mono, ui::Weight::Normal, 11.5f, ui::C("Accent"), nw, ui::S(170), ImGui::GetID(("##v" + name + prof).c_str()));
				od->AddRectFilled(ImVec2(rr.Min.x, rr.Max.y - line), rr.Max, ui::C("Line"));
			};
			if (imp)
				for (const json::Value& l : p["lines"].Arr()) rowOut(l["profile"].Str(), l["name"].Str() + (l["known"].Bool() ? "" : " (" + L::T("unknown") + ")"), l["now"].Str(), l["new"].Str());
			else
				for (int i : pend)
				{
					const ui::Combo& c = s.nvCombo[(size_t)i];
					std::string was;
					for (const auto& o : c.Items())
						if (o.Key == s.nvOrig[(size_t)i]) was = o.Label;
					rowOut("", sets[(size_t)i]["name"].Str(), was, c.Items()[(size_t)c.Index()].Label);
				}
			NoteBox(L::T("A backup of the original values is made first. Restore backup returns everything Toolbox changed in the driver. These are driver settings: no game process is touched, so it is the same for games under an anti-cheat."));
		}
		{
			ui::ButtonStyle b = ui::BtnStyle(0);
			b.width = -1;
			b.height = 34;
			b.margin = ui::Thick(0, 16, 0, 0);
			b.enabled = !busy && (!imp || (p["ok"].Bool() && p["changes"].Int() > 0));
			ui::Primary(b, true);
			std::string lbl = imp ? L::F("Import settings: {0}", {std::to_string(p["changes"].Int())}) : L::F("Apply changes: {0}", {std::to_string(pend.size())});
			if (ui::Button(lbl + "##nvok", b))
			{
				if (imp) s.nvAct.Start(bridge::NvdImportApply(p["file"].Str()));
				else
				{
					std::string items;
					for (int i : pend)
					{
						std::string k = s.nvCombo[(size_t)i].Key();
						items += (items.empty() ? "" : ",") + std::string("{\"id\":") + json::Quote(sets[(size_t)i]["id"].Str()) + ",\"value\":" + (k.empty() ? "null" : k) + "}";
					}
					s.nvAct.Start(bridge::NvdApply(s.nvTarget, "[" + items + "]"));
				}
			}
			if (BlockBtn(L::T("Cancel") + "##nvcancel", false, !busy)) s.nvOverlay = 0;
		}
		ui::Space(20);
		}
		ImGui::EndChild();
		return;
	}

	// ---------------------------------------------------------------- the sections at the left
	float leftW = std::round(ui::S(300));
	ImRect left(body.Min, ImVec2(body.Min.x + leftW, body.Max.y));
	dl->AddRectFilled(ImVec2(left.Max.x - line, left.Min.y), ImVec2(left.Max.x, left.Max.y), ui::C("Line"));
	ImGui::SetCursorScreenPos(left.Min);
	ImGui::BeginChild("##nvleft", left.GetSize(), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
	{
		ImDrawList* ld = ImGui::GetWindowDrawList();
		ImGui::SetCursorPos(ui::S(0, 10));
		ui::Box bx(left.Min.x, left.Max.x - line);
		int n = 0;
		auto secRow = [&](const std::string& key, const std::string& name, int count) {
			ImRect row = ui::Place(ImVec2(ui::AvailW(), std::round(ui::S(34))));
			bool hov = false;
			if (Hit(("##nvs" + key).c_str(), row, &hov)) s.nvSec = key;
			bool on = s.nvSec == key;
			if (on) ld->AddRectFilled(row.Min, row.Max, ui::C("Pop"));
			else if (hov) ld->AddRectFilled(row.Min, row.Max, ui::C("Panel2"));
			if (on) ld->AddRectFilled(row.Min, ImVec2(row.Min.x + ui::S(2), row.Max.y), ui::C("Accent"));
			float y = row.GetCenter().y;
			ui::LblAt(ld, ImVec2(row.Min.x + ui::S(24), y - ui::S(5)), Pad(++n), ui::C("Faint"), 10, 0.04f, ui::Weight::Normal);
			std::string cs = std::to_string(count);
			ImVec2 cz = ui::LblSize(cs, 10, 0.04f);
			ui::TextFit(ld, ImVec2(row.Min.x + ui::S(52), y - ui::FontPx(ui::Face::Ui, 13.5f) / 2), ui::Face::Ui, ui::Weight::Normal, 13.5f, ui::C(on ? "Strong" : "Text"), name, row.GetWidth() - ui::S(70) - cz.x - ui::S(16), ImGui::GetID(("##nvsn" + key).c_str()));
			ui::LblAt(ld, ImVec2(row.Max.x - ui::S(16) - cz.x, y - ui::S(5)), cs, ui::C("Faint"), 10, 0.04f, ui::Weight::Normal);
		};
		for (const json::Value& sc : d["sections"].Arr()) secRow(sc["key"].Str(), sc["name"].Str(), sc["count"].Int());
		ImRect hl = ui::Place(ImVec2(ui::AvailW() - ui::S(32), line), ui::Thick(16, 10, 16, 10));
		ld->AddRectFilled(hl.Min, hl.Max, ui::C("Line"));
		secRow("extra", L::T("Other settings of this profile"), (int)d["extra"].Arr().size());
		ImRect hl2 = ui::Place(ImVec2(ui::AvailW() - ui::S(32), line), ui::Thick(16, 10, 16, 6));
		ld->AddRectFilled(hl2.Min, hl2.Max, ui::C("Line"));
		{
			ui::Box ib(left.Min.x + ui::S(24), left.Max.x - ui::S(24));
			ui::Lbl(L::T("NVIDIA Profile Inspector files"), "Dim", ui::Thick(0, 8, 0, 4));
			if (BlockBtn(L::T("Import .nip") + "##nvimp", false, !busy, 6))
			{
				std::string f = NvPickNip();
				if (!f.empty()) s.nvPrev.Start(bridge::NvdImportPreview(f));
			}
			if (BlockBtn(L::T("Export .nip") + "##nvexp", false, !busy)) s.nvAct.Start(bridge::NvdExport(s.nvTarget));
			ui::Text(L::T("Export writes the values you set in this profile to Downloads."), 11, "Dim", false, true, ui::Thick(0, 6, 0, 0));
			if (!s.nvNote.empty()) ui::Text(s.nvNote, 11.5f, s.nvNoteErr ? "Warn" : "Text", false, true, ui::Thick(0, 12, 0, 0));
		}
		ui::Space(16);
	}
	ImGui::EndChild();

	// ---------------------------------------------------------------- the settings
	ImRect main(ImVec2(left.Max.x, body.Min.y), body.Max);
	float fh = std::round(ui::S(50));
	ImRect filt(main.Min, ImVec2(main.Max.x, main.Min.y + fh));
	dl->AddRectFilled(ImVec2(filt.Min.x, filt.Max.y - line), filt.Max, ui::C("Line"));
	bool extra = s.nvSec == "extra";
	if (!extra)
	{
		int nb = 0, na = 0, ns = 0;
		for (const json::Value& st : sets)
			if (st["section"].Str() == s.nvSec) (st["level"].Str() == "basic" ? nb : st["level"].Str() == "advanced" ? na : ns)++;
		float x = filt.Min.x + ui::S(20), y = filt.GetCenter().y - ui::S(13), w = 0;
		if (NvChip(dl, ImVec2(x, y), L::T("Basic") + " " + std::to_string(nb), s.nvLevel == 0, &w)) s.nvLevel = 0;
		x += w + ui::S(8);
		if (NvChip(dl, ImVec2(x, y), L::T("+ advanced") + " " + std::to_string(na), s.nvLevel == 1, &w)) s.nvLevel = 1;
		x += w + ui::S(8);
		if (NvChip(dl, ImVec2(x, y), L::T("+ service") + " " + std::to_string(ns), s.nvLevel == 2, &w)) s.nvLevel = 2;
	}
	ImGui::SetCursorScreenPos(ImVec2(filt.Max.x - ui::S(260), filt.GetCenter().y - ui::S(15)));
	{
		ui::Box bx(filt.Max.x - ui::S(260), filt.Max.x - ui::S(20));
		ui::Input("##nvq", s.nvQuery, 240, ui::Thick(0), 80);
		if (s.nvQuery.empty()) ui::LblAt(dl, ImVec2(filt.Max.x - ui::S(250), filt.GetCenter().y - ui::S(5)), L::T("Search all settings"), ui::C("Faint"), 9.5f, 0.06f, ui::Weight::Normal);
	}
	ImRect list(ImVec2(main.Min.x, filt.Max.y), main.Max);
	ImGui::SetCursorScreenPos(list.Min);
	ImGui::BeginChild("##nvlist", list.GetSize(), ImGuiChildFlags_None, ImGuiWindowFlags_NoBackground);
	{
		ImDrawList* cd = ImGui::GetWindowDrawList();
		ImGui::SetCursorPos(ImVec2(0, 0));
		ui::Box bx(list.Min.x + ui::S(20), list.Max.x - ui::S(24));
		float cw = ui::AvailW();
		std::string q = s.nvQuery;
		std::transform(q.begin(), q.end(), q.begin(), [](unsigned char c) { return (char)std::tolower(c); });
		auto low = [](std::string t) {
			std::transform(t.begin(), t.end(), t.begin(), [](unsigned char c) { return (char)std::tolower(c); });
			return t;
		};
		if (extra)
		{
			ui::Text(L::F("Settings this profile holds that are not in the sections (the driver knows {0} more hidden settings). They are shown as they are; change them through a .nip import.", {std::to_string(d["hidden_total"].Int())}), 12, "Dim", false, true, ui::Thick(0, 14, 0, 8));
			for (const json::Value& x : d["extra"].Arr())
			{
				if (!q.empty() && low(x["name"].Str()).find(q) == std::string::npos && low(x["id"].Str()).find(q) == std::string::npos) continue;
				ImRect rr = ui::Place(ImVec2(cw, std::round(ui::S(40))));
				ui::TextFit(cd, ImVec2(rr.Min.x, rr.Min.y + ui::S(5)), ui::Face::Ui, ui::Weight::Normal, 13, ui::C("Strong"), x["name"].Str(), cw - ui::S(220), ImGui::GetID(("##xn" + x["id"].Str()).c_str()));
				ui::LblAt(cd, ImVec2(rr.Min.x, rr.Min.y + ui::S(24)), x["id"].Str() + (x["user"].Bool() ? "" : " \xC2\xB7 " + L::T("NVIDIA's value")), ui::C("Faint"), 9, 0.04f, ui::Weight::Normal);
				ui::TextAt(cd, ImVec2(rr.Max.x - ui::S(200), rr.Min.y + ui::S(12)), ui::Face::Mono, ui::Weight::Normal, 12, ui::C("Text"), x["value"].Str());
				cd->AddRectFilled(ImVec2(rr.Min.x, rr.Max.y - line), rr.Max, ui::C("Line"));
			}
			if (d["extra"].Arr().empty()) ui::Text(L::T("This profile holds no other settings."), 12, "Dim", false, true);
		}
		else
		{
			// the header row
			ImRect hr = ui::Place(ImVec2(cw, std::round(ui::S(34))));
			ui::LblAt(cd, ImVec2(hr.Min.x, hr.GetCenter().y - ui::S(5)), L::T("Setting and what it does"), ui::C("Dim"), 9.5f, 0.12f, ui::Weight::Normal);
			ui::LblAt(cd, ImVec2(hr.Max.x - ui::S(200), hr.GetCenter().y - ui::S(5)), L::T("Value"), ui::C("Dim"), 9.5f, 0.12f, ui::Weight::Normal);
			cd->AddRectFilled(ImVec2(hr.Min.x, hr.Max.y - line), hr.Max, ui::C("Line"));
			int shown = 0;
			for (int i = 0; i < (int)sets.size() && i < (int)s.nvCombo.size(); i++)
			{
				const json::Value& st = sets[(size_t)i];
				if (q.empty())
				{
					if (st["section"].Str() != s.nvSec || NvLevelOf(st["level"].Str()) > s.nvLevel) continue;
				}
				else if (low(st["name"].Str()).find(q) == std::string::npos && low(st["inspector"].Str()).find(q) == std::string::npos && low(st["desc"].Str()).find(q) == std::string::npos && low(st["id"].Str()).find(q) == std::string::npos)
					continue;
				shown++;
				ImGui::PushID(i);
				float textW = cw - ui::S(232);
				std::string name = st["name"].Str(), desc = st["desc"].Str(), ins = st["inspector"].Str() + " \xC2\xB7 " + st["id"].Str();
				ImVec2 ns = ui::Measure(ui::Face::Ui, ui::Weight::Medium, 14, name);
				ImVec2 ds = ui::Measure(ui::Face::Ui, ui::Weight::Normal, 12.5f, desc, textW);
				float h = ui::S(12) + ns.y + ui::S(4) + ds.y + ui::S(6) + ui::S(14) + ui::S(12);
				ImRect rr = ui::Place(ImVec2(cw, std::round(std::max(h, ui::S(56)))));
				bool changed = s.nvCombo[(size_t)i].Key() != s.nvOrig[(size_t)i];
				if (changed) cd->AddRectFilled(ImVec2(rr.Min.x - ui::S(20), rr.Min.y), ImVec2(rr.Min.x - ui::S(17), rr.Max.y), ui::C("Accent"));
				float y = rr.Min.y + ui::S(12);
				ui::TextAt(cd, ImVec2(rr.Min.x, y), ui::Face::Ui, ui::Weight::Medium, 14, ui::C("Strong"), name, textW);
				NvTag(cd, ImVec2(rr.Min.x + std::min(ns.x, textW) + ui::S(8), y + ui::S(1)), NvLevelName(st["level"].Str()));
				y += ns.y + ui::S(4);
				ui::TextAt(cd, ImVec2(rr.Min.x, y), ui::Face::Ui, ui::Weight::Normal, 12.5f, ui::C("Text"), desc, 0, textW);
				y += ds.y + ui::S(6);
				ui::LblAt(cd, ImVec2(rr.Min.x, y), ins, ui::C("Faint"), 9, 0.03f, ui::Weight::Normal, textW);
				ImVec2 save = ImGui::GetCursorScreenPos();
				ImGui::SetCursorScreenPos(ImVec2(rr.Max.x - ui::S(200), rr.Min.y + ui::S(10)));
				{
					ui::Box cb(rr.Max.x - ui::S(200), rr.Max.x);
					s.nvCombo[(size_t)i].enabled = !busy && st["editable"].Bool();
					s.nvCombo[(size_t)i].Draw("##nvc");
				}
				ImGui::SetCursorScreenPos(save);
				if (changed) ui::LblAt(cd, ImVec2(rr.Max.x - ui::S(200), rr.Min.y + ui::S(44)), L::T("Waits for Apply"), ui::C("Accent"), 8.5f, 0.1f, ui::Weight::Normal);
				else if (!st["set"].Bool()) ui::LblAt(cd, ImVec2(rr.Max.x - ui::S(200), rr.Min.y + ui::S(44)), st["from"].Str() == "global" ? L::T("From the global profile") : L::T("Not set in this profile"), ui::C("Faint"), 8.5f, 0.1f, ui::Weight::Normal);
				else if (!st["user"].Bool()) ui::LblAt(cd, ImVec2(rr.Max.x - ui::S(200), rr.Min.y + ui::S(44)), L::T("NVIDIA's value"), ui::C("Faint"), 8.5f, 0.1f, ui::Weight::Normal);
				cd->AddRectFilled(ImVec2(rr.Min.x, rr.Max.y - line), rr.Max, ui::C("Line"));
				ImGui::PopID();
			}
			if (shown == 0) ui::Text(L::T("Nothing fits the search."), 12, "Dim", false, true, ui::Thick(0, 14, 0, 0));
		}
		ui::Space(24);
	}
	ImGui::EndChild();
}
