// The window inside the work area of its monitor, without Windows (tested by lab/unit.cpp). Pixels.
#pragma once
#include <algorithm>

namespace fit {

struct Box {
	int l = 0, t = 0, r = 0, b = 0;
	int W() const { return r - l; }
	int H() const { return b - t; }
};

/// The minimum size never exceeds the work area: 700 DIP at 150 % do not fit 1920 x 1080 with a taskbar.
inline int Min(int wanted, int work) { return std::min(wanted, work); }

/// `want` cut to the work area and moved into it, so the title bar can always be reached.
inline Box Into(Box want, Box work)
{
	int w = std::min(want.W(), work.W()), h = std::min(want.H(), work.H());
	int l = std::clamp(want.l, work.l, work.r - w), t = std::clamp(want.t, work.t, work.b - h);
	return {l, t, l + w, t + h};
}

inline Box Centred(int w, int h, Box work)
{
	int l = work.l + (work.W() - w) / 2, t = work.t + (work.H() - h) / 2;
	return Into({l, t, l + w, t + h}, work);
}

} // namespace fit
