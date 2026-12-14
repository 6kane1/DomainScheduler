// The two-click question of ui::ConfirmBtn and of the delete icons, without drawing (tested by lab/unit.cpp).
#pragma once
#include <string>
#include <string_view>

namespace ui {

struct ConfirmState {
	static constexpr double Hold = 4.0;       // the question stays this long
	static constexpr double MinPause = 0.5;   // a double click is not an answer

	/// Before drawing: true while the question stands. `what` names the target: another target is another question.
	bool Armed(double now, int frame, std::string_view what)
	{
		if (lastFrame < frame - 1 || now - since >= Hold || what != target) armed = false;
		lastFrame = frame;
		target = what;
		return armed;
	}
	/// A click: true when it answers the question, else it asks it.
	bool Click(double now)
	{
		if (armed && now - since < MinPause) return false;
		armed = !armed;
		since = now;
		return !armed;
	}

	bool armed = false;
	double since = 0;
	int lastFrame = -10;
	std::string target;
};

} // namespace ui
