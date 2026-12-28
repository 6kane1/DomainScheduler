#pragma once
// The spectrum strip of domainos.dev: the colours run to the right, one period is 110 px and takes 7 s. The place comes
// from the clock of the living background, so the strip moves and stands together with it and asks for no frames itself.
#include <algorithm>
#include <cmath>

#include "imgui.h"

namespace spectrum {

/// The colour at u, one period is 0..1 (the 24 stops of the website, the last one meets the first).
inline ImU32 At(float u)
{
	static const unsigned c[] = {0xfd7f82, 0xfe8d71, 0xfe995d, 0xfca441, 0xf3b125, 0xe1be18, 0xc9c914, 0xa4d42f, 0x72da5b, 0x36db85, 0x03d4a6, 0x14cabb, 0x17c1c9, 0x12b8d5, 0x01aee5, 0x2ca2f6, 0x5895fc, 0x7989fd, 0x967cfb, 0xb271f2, 0xcb69e1, 0xe165ca, 0xf366b1, 0xfc7097};
	constexpr int n = (int)(sizeof c / sizeof c[0]);
	u = (u - std::floor(u)) * n;
	const int i = std::min((int)u, n - 1);
	const float f = u - (float)i;
	const unsigned a = c[i], b = c[(i + 1) % n];
	auto ch = [&](int s) { return (int)std::lround((float)(a >> s & 255) * (1 - f) + (float)(b >> s & 255) * f); };
	return IM_COL32(ch(16), ch(8), ch(0), 255);
}

/// w, h and scale are in pixels of the screen; `seconds` is the time the background has moved.
inline void Draw(ImDrawList* dl, ImVec2 p, float w, float h, float scale, double seconds)
{
	const float period = 110 * scale, shift = (float)std::fmod(seconds / 7.0, 1.0), r = h / 2;
	auto col = [&](float x) { return At(x / period - shift); };
	dl->AddCircleFilled(ImVec2(p.x + r, p.y + r), r, col(r));
	dl->AddCircleFilled(ImVec2(p.x + w - r, p.y + r), r, col(w - r));
	const int n = std::max(1, (int)std::ceil((w - h) / (4 * scale)));
	const float step = (w - h) / (float)n;
	for (int i = 0; i < n; i++)
	{
		const float a = r + step * (float)i, b = a + step;
		dl->AddRectFilledMultiColor(ImVec2(p.x + a, p.y), ImVec2(p.x + b, p.y + h), col(a), col(b), col(b), col(a));
	}
}

} // namespace spectrum
