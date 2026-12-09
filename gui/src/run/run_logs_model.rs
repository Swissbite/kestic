// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CXX-Qt `RunLogsModel` implementation (`QAbstractListModel` for the readable log of a run).

use crate::models::qobject;
use crate::run::run_log_texts::{
    LevelFilter, LogRowView, copy_text, log_rows, longest_severity_text, row_matches,
};
use crate::state_cache::shared_state;
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use kestic_core::sync::LockUnpoisoned;
use std::cell::RefCell;
use std::pin::Pin;

model_row!(LogRow {
    line_text: String => "lineText",
    level: String => "level",
    time_text: String => "timeText",
    severity_text: String => "severityText",
    raw_line: String => "rawLine",
    accessible_text: String => "accessibleText",
} hidden {
    view: LogRowView,
});

impl LogRow {
    fn of(view: &LogRowView) -> Self {
        Self {
            line_text: view.text.clone(),
            level: view.level.to_string(),
            time_text: view.time.clone(),
            severity_text: view.severity.clone(),
            raw_line: view.raw.clone(),
            accessible_text: view.accessible_name(),
            view: view.clone(),
        }
    }
}

/// The rows of the run detail currently shown, read once per run detail.
#[derive(Default)]
struct ParsedLog {
    run_id: String,
    line_count: usize,
    rows: Vec<LogRowView>,
}

#[derive(Default)]
pub struct RunLogsModelRust {
    rows: Vec<LogRow>,
    level_filter: String,
    query: String,
    parsed: RefCell<ParsedLog>,
}

impl RunLogsModelRust {
    fn compute_rows(&self) -> Vec<LogRow> {
        let guard = shared_state().lock_unpoisoned();
        let Some(detail) = &guard.run_detail else {
            return Vec::new();
        };
        let mut parsed = self.parsed.borrow_mut();
        if parsed.run_id != detail.run.id().as_str() || parsed.line_count != detail.log_lines.len()
        {
            *parsed = ParsedLog {
                run_id: detail.run.id().as_str().to_string(),
                line_count: detail.log_lines.len(),
                rows: log_rows(&detail.log_lines),
            };
        }
        let filter = LevelFilter::parse(&self.level_filter);
        parsed
            .rows
            .iter()
            .filter(|row| row_matches(row, filter, &self.query))
            .map(LogRow::of)
            .collect()
    }
}

list_model!(
    RunLogsModel,
    LogRow,
    same: |a, b| a == b,
    begin_reset: begin_reset_logs,
    end_reset: end_reset_logs,
    index: index_logs,
    changed: data_changed_logs,
);

impl qobject::RunLogsModel {
    pub(crate) fn set_filter(mut self: Pin<&mut Self>, level_filter: &QString, query: &QString) {
        {
            let mut rust = self.as_mut().rust_mut();
            rust.level_filter = level_filter.to_string();
            rust.query = query.to_string();
        }
        self.sync();
    }

    /// The shown rows as «Copy Log» copies them: time, severity and text per line.
    pub(crate) fn copy_text(&self) -> QString {
        let views: Vec<LogRowView> = self.rows.iter().map(|r| r.view.clone()).collect();
        QString::from(&copy_text(&views))
    }

    /// The longest severity word in the GUI language, for the width of the severity column.
    pub(crate) fn longest_severity_text(&self) -> QString {
        QString::from(&longest_severity_text())
    }
}
