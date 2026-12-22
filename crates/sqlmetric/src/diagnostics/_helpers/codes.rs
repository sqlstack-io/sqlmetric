//! The printed form of diagnostic codes.

use crate::diagnostics::types::DiagnosticCode;

/// The code as printed, such as `SM007`.
pub(crate) fn code_text(code: DiagnosticCode) -> &'static str {
    match code {
        DiagnosticCode::DuplicateName => "SM001",
        DiagnosticCode::UnknownReference => "SM002",
        DiagnosticCode::InvalidExpression => "SM003",
        DiagnosticCode::UnknownColumn => "SM004",
        DiagnosticCode::MetricCycle => "SM005",
        DiagnosticCode::NoJoinPath => "SM006",
        DiagnosticCode::AmbiguousJoinPath => "SM007",
        DiagnosticCode::MissingTimeSpine => "SM008",
        DiagnosticCode::InvalidEntity => "SM009",
        DiagnosticCode::InvalidMetric => "SM010",
        DiagnosticCode::InvalidTime => "SM011",
        DiagnosticCode::Unsupported => "SM012",
        DiagnosticCode::Untranslatable => "SM013",
        DiagnosticCode::MissingContext => "SM014",
        DiagnosticCode::UnknownType => "SM015",
        DiagnosticCode::InvalidExport => "SM016",
        DiagnosticCode::UnreadableProject => "SM017",
    }
}
