// The parts of the window that need no Windows, tested on the build machine (build.sh) with AddressSanitizer.
#include <cstdio>
#include <string>

#include "../app/src/confirm.h"
#include "../app/src/fit.h"
#include "../app/src/json.h"

static int g_fails = 0;
#define CHECK(x) do { if (!(x)) { printf("FAIL  %s:%d  %s\n", __func__, __LINE__, #x); g_fails++; } } while (0)

// The crash of 2.1.1-test6: the profile of the Game profile tool was read after a list had reloaded the data.
static void OldDataLivesToTheEndOfTheFrame()
{
	json::Kept d;
	d = json::Parse(R"({"profile":{"own":true,"name":"a name that does not fit into the string itself"},"games":[1,2,3]})");
	const json::Value& p = d["profile"];
	const auto& games = d["games"].Arr();
	for (int i = 0; i < 3; i++) d = json::Parse(R"({"profile":{"own":false}})");
	CHECK(p["own"].Bool() && p["name"].Str().size() > 30 && games.size() == 3);
	CHECK(!d["profile"]["own"].Bool(true));
	json::Retired().clear();   // the next frame
	CHECK(json::Retired().empty());
}

static void ADoubleClickConfirmsNothing()
{
	ui::ConfirmState c;
	CHECK(!c.Armed(10.0, 1, "Remove a.exe"));
	CHECK(!c.Click(10.0));
	CHECK(c.Armed(10.1, 2, "Remove a.exe"));
	CHECK(!c.Click(10.15));   // the second half of a double click
	CHECK(c.Armed(10.6, 3, "Remove a.exe"));
	CHECK(c.Click(10.6));
	CHECK(!c.Armed(10.7, 4, "Remove a.exe"));
}

static void AnotherTargetIsAnotherQuestion()
{
	ui::ConfirmState c;
	c.Armed(10.0, 1, "Remove a.exe");
	c.Click(10.0);
	CHECK(!c.Armed(11.0, 2, "Remove b.exe"));
	CHECK(!c.Click(11.0));   // asks for b, removes nothing
	CHECK(c.Armed(11.1, 3, "Remove b.exe"));
	CHECK(!c.Armed(15.1, 4, "Remove b.exe"));   // expired
	c.Click(15.1);
	CHECK(!c.Armed(15.2, 9, "Remove b.exe"));   // it was off the screen
}

static void TheWindowFitsTheUsualLaptop()
{
	// 1920 x 1080 with a 48 DIP taskbar
	struct { float s; } scales[] = {{1.0f}, {1.25f}, {1.5f}, {1.75f}};
	for (auto& x : scales)
	{
		fit::Box work{0, 0, 1920, 1080 - (int)(48 * x.s)};
		fit::Box w = fit::Centred((int)(1340 * x.s), (int)(840 * x.s), work);
		CHECK(w.l >= 0 && w.t >= 0 && w.r <= work.r && w.b <= work.b);
		CHECK(fit::Min((int)(700 * x.s), work.H()) <= w.H() && fit::Min((int)(1180 * x.s), work.W()) <= w.W());
	}
	// a place saved on a monitor to the left, and one that is gone
	fit::Box left{-1920, 0, 0, 1040}, main{0, 0, 1920, 1040};
	fit::Box a = fit::Into({-1500, 100, -160, 940}, left);
	CHECK(a.l == -1500 && a.t == 100 && a.W() == 1340);
	a = fit::Into({-1500, 900, -160, 1740}, main);
	CHECK(a.l == 0 && a.b == 1040 && a.H() == 840);
}

int main()
{
	OldDataLivesToTheEndOfTheFrame();
	ADoubleClickConfirmsNothing();
	AnotherTargetIsAnotherQuestion();
	TheWindowFitsTheUsualLaptop();
	printf("%s\n", g_fails ? "window units: FAILED" : "window units: ok");
	return g_fails != 0;
}
