#pragma once

#include <cstdint>

// Creates the QApplication (required so qqc2-desktop-style can render through the
// user's QStyle / KDE colour scheme), loads the QML module and runs the event loop.
std::int32_t airdeck_run();

// Returns true when the active Qt/KDE style or palette uses a translucent window
// background (e.g. kwin-effects-glass / GlassDark), so we avoid drawing a second border.
bool airdeck_is_translucent_theme();

// Positions the popover window on the single monitor containing (ax, ay) (or the primary
// screen when coordinates are unavailable), and configures X11 taskbar/shadow hints.
void airdeck_place_at_tray(std::int32_t ax, std::int32_t ay, std::int32_t card_w, std::int32_t card_h);
