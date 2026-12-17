// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

#include <QQmlApplicationEngine>
#include <cstdint>
#include "rust/cxx.h"

namespace kestic::bridge {

void copy_to_clipboard(rust::Str text);

bool open_external_url(rust::Str url);

bool has_open_popup_in_active_window();

rust::String i18n_subs(rust::Str msgid, rust::Slice<const rust::Str> args);

rust::String i18np_subs(rust::Str singular, rust::Str plural, std::int64_t n, rust::Slice<const rust::Str> args);
rust::String format_count(std::int64_t n);
rust::String format_decimal(double value, std::int32_t decimals);

rust::String format_date(std::int32_t year, std::int32_t month, std::int32_t day, bool long_format);

std::int32_t local_offset_seconds(std::int64_t unix_secs);

rust::Vec<rust::String> ui_languages();

void install_keyboard_handlers(QQmlApplicationEngine& engine);

} // namespace kestic::bridge
