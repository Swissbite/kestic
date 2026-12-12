// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M5 GUI smoke dispatcher: destination scenarios live in `smoke_m5_destinations.cpp`,
// restic installation and source scenarios in `smoke_m5_restic_install.cpp`.

#include "src/smoke/smoke_m5_util.h"

namespace kestic::smoke {

void run_m5_smoke_scenario(
    QQmlApplicationEngine& engine,
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang
) {
    (void)engine;
    const m3::Ctx ctx { window, backend, out_path, lang };
    m3::ScenarioFn run = nullptr;
    for (auto find : { find_m5_destinations_scenario, find_m5_restic_install_scenario }) {
        run = run ? run : find(scen);
    }
    exit_scenario("M5", scen, run ? run(ctx) : -1, 599, *warnings);
}

} // namespace kestic::smoke
