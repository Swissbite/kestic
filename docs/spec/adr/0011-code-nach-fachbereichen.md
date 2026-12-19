# ADR 0011: Code nach Fachbereichen, D-Bus als einzige stabile Schnittstelle

- Status: angenommen
- Datum: 2026-12-02

## Kontext

`core/src`, `daemon/src/service` und `gui/src` lagen flach: 69, 27 und 38 Rust-Dateien auf einer Ebene, dazu 67 QML-Dateien in `gui/src/qml/`. In Rust sind Module auch Sichtbarkeitsgrenzen; flach heisst, dass fast alles alles sieht und kein Bereich eine eigene Schnittstelle hat. Lange Pfade wie `crate::destination::generic::missing_credentials(…)` machen jede Verschiebung zu vielen Änderungen ohne Mehrwert.

AC-M4-00-1 (c) verlangte beim Aufteilen in M4, dass die öffentliche API von `core` unverändert bleibt. Der Test dazu hielt die 19 obersten Module von damals fest. Damit blieben Namen wie `history`, `scheduler` und `backup_progress` oben, auch wo das Glossar einen Bereich vorgibt (Lauf = `Run`, Zeitplan = `Schedule`).

## Entscheid

- Code liegt nach Fachbereichen: ab drei Dateien ein Ordner `<bereich>/` neben der Wurzel `<bereich>.rs`, ohne `mod.rs`. Bereichsnamen kommen aus dem [Glossar](../glossary.md) und sind in `core`, Daemon und GUI gleich. In der GUI liegen QML-Dateien, Modelle und Texte einer Seite zusammen im Ordner ihres Bereichs.
- Die Sichtbarkeit zieht die Grenze eines Bereichs: privat, `pub(super)`, `pub(crate)`, `pub` nur für andere Crates und Tests.
- Pfade: `use` statt langer Pfade; geprüft mit `clippy::absolute_paths` im ganzen Workspace.
- Die einzige stabile Schnittstelle nach aussen ist das D-Bus-Interface laut [dbus-api.md](../dbus-api.md). Die API von `core` ist eine interne Schnittstelle des Workspaces: Sie darf sich mit jedem Umbau ändern; `daemon` und `gui` ziehen im selben Pull Request nach.

Die Regeln im Einzelnen und die Bereichstabellen stehen in [architecture.md](../architecture.md) §Code-Struktur.

## Konsequenzen

- AC-M4-00-1 (c) ist im Teil «die öffentliche API von `core` bleibt unverändert» abgelöst; der Teil zum D-Bus-Interface gilt weiter und ist durch AC-M6-67-2 (a) belegt.
- Module, die nur wegen AC-M4-00-1 (c) oben lagen, sind in ihren Bereich gezogen (M6-S68).
- Ein Bruch zwischen `core`, `daemon` und `gui` fällt beim Kompilieren auf; eine Änderung am D-Bus-Interface braucht eine Änderung an dbus-api.md und fällt sonst im Test auf.
- Neue Module brauchen einen Bereich oder bleiben als Einzelstück flach. Ein Bereich hat eine klare Abgrenzung; Sammelordner, deren Name nichts über den Inhalt sagt (`app`, `misc`, `utils`), gibt es nicht. Der Daemon-Bereich `state` ist so abgegrenzt: der Zustand, den der Daemon hält, zwischenspeichert und über `StatusChanged` und den Tray veröffentlicht.
