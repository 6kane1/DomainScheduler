// The light of light.h computed on the processor: the tray window (GDI) and the pictures of the lab, which have no
// Direct3D. Keep the numbers equal to the shader's.
#pragma once
#include <algorithm>
#include <cmath>

namespace lightcpu {
inline float Fract(float x) { return x - std::floor(x); }
inline float Hash(float x, float y) { return (float)(std::sin(x * 12.9898 + y * 78.233) * 43758.5453 - std::floor(std::sin(x * 12.9898 + y * 78.233) * 43758.5453)); }
inline float Noise(float x, float y)
{
	float ix = std::floor(x), iy = std::floor(y), fx = x - ix, fy = y - iy;
	auto q = [](float f) { return f * f * f * (f * (f * 6 - 15) + 10); };
	fx = q(fx), fy = q(fy);
	float a = Hash(ix, iy), b = Hash(ix + 1, iy), c = Hash(ix, iy + 1), d = Hash(ix + 1, iy + 1);
	return (a + (b - a) * fx) + ((c + (d - c) * fx) - (a + (b - a) * fx)) * fy;
}
inline float Step(float a, float b, float x) { x = std::clamp((x - a) / (b - a), 0.0f, 1.0f); return x * x * (3 - 2 * x); }
/// The colour at u, v (0..1, v up) of a picture with the given width / height; out: r, g, b 0..1.
inline void At(float u, float v, float aspect, float T, float level, float open, float* out)
{
	float px = (u - .5f) * aspect, py = v - .5f, t = T * .045f, dx = px - .2f * aspect, d2 = dx * dx + py * py;
	float qx = Noise(px * 1.1f + t, py * 1.1f - t * .6f), qy = Noise(px * 1.1f - t * .5f + 7.3f, py * 1.1f + t * .8f + 7.3f);
	float wx = Noise(px * 1.5f + qx * 1.9f + t, py * 1.5f + qy * 1.9f + t), wy = Noise(px * 1.3f - qx * 1.6f - t * .7f + 3.1f, py * 1.3f - qy * 1.6f - t * .7f + 3.1f);
	(void)wy;
	float a = (px * .9f + py * 1.5f) * 2.1f + wx * 6.2f + qy * 2.6f + T * .07f + .55f * std::exp(-d2 * 7);
	float y = std::pow(std::max(.5f + .5f * std::sin(a), 1e-5f), 3.2f) * (.72f + .28f * std::sin(a * .37f + 1)), k = std::sin(a) * .5f + .5f;
	float g = open * Step(.5f, .8f, v) * (1 - Step(.86f, .95f, v)) * Step(.27f, .42f, u), gain = level + (1 - level) * g;
	for (int i = 0; i < 3; i++)
	{
		float s = .5f + .5f * std::cos(6.28318f * (k * 1.15f + px * .3f - py * .12f + t * 1.4f + (float)i * .3333f));
		s += (s * s * (3 - 2 * s) - s) * .6f;
		float o = .028f + s * Step(.03f, .3f, y) * (.3f + y * .7f) * gain;
		o = o / (1 + std::max(0.0f, o - .55f) * 1.6f);
		out[i] = std::clamp(o, 0.0f, 1.0f);
	}
}
} // namespace lightcpu
