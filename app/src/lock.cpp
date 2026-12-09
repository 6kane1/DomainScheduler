// 2.1.0-test38: the lock screen. Toolbox runs on Domain OS only: when the core finds no Domain OS marks
// (core/src/ffi/app.rs, domain_os_missing) it starts nothing and dos_app_start returns -2; the window then shows
// this screen instead of the shell. Nothing is applied, nothing is changed. Owner: main.cpp (Render, WndProc).
#include <windows.h>
#include <shellapi.h>

#include <algorithm>
#include <cmath>
#include <string>

#include "chrome.h"
#include "dos_core.h"
#include "theme.h"
#include "ui.h"

namespace {
bool Ru()
{
	char* l = dos_lang();
	bool ru = l && l[0] == 'r' && l[1] == 'u';
	if (l) dos_free_str(l);
	return ru;
}

void Open(const wchar_t* url) { ShellExecuteW(nullptr, L"open", url, nullptr, nullptr, SW_SHOWNORMAL); }
} // namespace

void DrawLock(HWND hwnd)
{
	static const bool ru = Ru();
	ImGuiViewport* vp = ImGui::GetMainViewport();
	ImGui::SetNextWindowPos(vp->Pos);
	ImGui::SetNextWindowSize(vp->Size);
	ImGui::Begin("##lock", nullptr, ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_NoBringToFrontOnFocus | ImGuiWindowFlags_NoScrollWithMouse | ImGuiWindowFlags_NoBackground | ImGuiWindowFlags_NoNav);
	ui::PushFont(ui::Face::Ui, ui::Weight::Normal, ui::FsBody);
	chrome::ClearHits();
	ImDrawList* dl = ImGui::GetWindowDrawList();
	ImRect full(vp->Pos, vp->Pos + vp->Size);
	dl->AddRectFilled(full.Min, full.Max, ui::C("Bg"));
	if (!IsZoomed(hwnd)) ui::DrawEdges(dl, full, ui::C("Line2"), ui::Thick(1));

	// caption: logo, name, close
	float cap = std::round(ui::S(44));
	dl->AddLine(ImVec2(full.Min.x, full.Min.y + cap), ImVec2(full.Max.x, full.Min.y + cap), ui::C("Line"));
	chrome::Logo(dl, ImVec2(full.Min.x + std::round(ui::S(14)), full.Min.y + std::round((cap - ui::S(18)) * 0.5f)), 18);
	ui::TextAt(dl, ImVec2(full.Min.x + ui::S(42), full.Min.y + (cap - ui::S(18)) * 0.5f), ui::Face::Ui, ui::Weight::Semi, 13.5f, ui::C("Strong"), "Toolbox");
	chrome::CapButton(hwnd, chrome::Cap::Close, ImVec2(full.Max.x - ui::S(44), full.Min.y), ru ? "Закрыть" : "Close");

	// footer
	float foot = std::round(ui::S(34));
	dl->AddLine(ImVec2(full.Min.x, full.Max.y - foot), ImVec2(full.Max.x, full.Max.y - foot), ui::C("Line"));
	ui::LblAt(dl, ImVec2(full.Min.x + ui::S(16), full.Max.y - foot + (foot - ui::S(10)) * 0.5f), ru ? "Domain OS Toolbox. Ничего не изменено" : "Domain OS Toolbox. Nothing changed", ui::C("Faint"));

	// body
	float x = full.Min.x + ui::S(64);
	float w = full.GetWidth() - ui::S(128);
	const char* title = ru ? "Toolbox работает только на Domain OS" : "Toolbox works on Domain OS only";
	const char* text = ru
		? "Toolbox ставится вместе с плейбуком Domain OS и настраивает именно его. На этом компьютере Domain OS не установлен или был откачен, поэтому Toolbox ничего не меняет."
		: "Toolbox comes with the Domain OS playbook and tunes exactly that. Domain OS is not installed on this PC or was undone, so Toolbox changes nothing.";
	ImVec2 th = ui::Measure(ui::Face::Ui, ui::Weight::Semi, 30.0f, title, w);
	ImVec2 tt = ui::Measure(ui::Face::Ui, ui::Weight::Normal, 14.0f, text, std::min(w, ui::S(640)));
	float blockH = th.y + ui::S(14) + tt.y + ui::S(28) + ui::S(40);
	float y = full.Min.y + cap + std::max(ui::S(24), (full.GetHeight() - cap - foot - blockH) * 0.5f);
	ui::TextAt(dl, ImVec2(x, y), ui::Face::Ui, ui::Weight::Semi, 30.0f, ui::C("Strong"), title, 0, w);
	y += th.y + ui::S(14);
	ui::TextAt(dl, ImVec2(x, y), ui::Face::Ui, ui::Weight::Normal, 14.0f, ui::C("Text"), text, 0, std::min(w, ui::S(640)));
	y += tt.y + ui::S(28);

	ImGui::SetCursorScreenPos(ImVec2(x, y));
	ui::ButtonStyle p = ui::BtnStyle(150);
	ui::Primary(p);
	if (ui::Button(ru ? "Скачать Domain OS##dl" : "Download Domain OS##dl", p))
		Open(ru ? L"https://6kane1.github.io/DomainOS/ru/download.html" : L"https://6kane1.github.io/DomainOS/download.html");
	ImRect r = ui::LastRect();
	ImGui::SetCursorScreenPos(ImVec2(r.Max.x + ui::S(10), y));
	if (ui::Btn(ru ? "Как установить##how" : "How to install##how", 120))
		Open(ru ? L"https://6kane1.github.io/DomainOS/ru/install.html" : L"https://6kane1.github.io/DomainOS/install.html");
	r = ui::LastRect();
	ImGui::SetCursorScreenPos(ImVec2(r.Max.x + ui::S(10), y));
	if (ui::Btn(ru ? "Закрыть##close" : "Close##close", 96)) PostMessageW(hwnd, WM_CLOSE, 0, 0);

	ui::PopFont();
	ImGui::End();
}
