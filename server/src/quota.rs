use std::time::{SystemTime, UNIX_EPOCH};

use crate::json::JsonValue;

#[derive(Clone, PartialEq, ::prost::Message)]
pub struct RetrieveUserQuotaSummaryResponse {
    #[prost(message, optional, tag = "1")]
    pub groups: ::core::option::Option<QuotaSummaryGroups>,
}

#[derive(Clone, PartialEq, ::prost::Message)]
pub struct QuotaSummaryGroups {
    #[prost(message, repeated, tag = "2")]
    pub groups: ::prost::alloc::vec::Vec<QuotaSummaryGroup>,
}

#[derive(Clone, PartialEq, ::prost::Message)]
pub struct QuotaSummaryGroup {
    #[prost(message, repeated, tag = "1")]
    pub buckets: ::prost::alloc::vec::Vec<QuotaSummaryBucket>,
    #[prost(string, tag = "2")]
    pub display_name: ::prost::alloc::string::String,
    #[prost(string, tag = "3")]
    pub description: ::prost::alloc::string::String,
}

#[derive(Clone, PartialEq, ::prost::Message)]
pub struct QuotaSummaryBucket {
    #[prost(string, tag = "1")]
    pub bucket_id: ::prost::alloc::string::String,
    #[prost(string, tag = "2")]
    pub display_name: ::prost::alloc::string::String,
    #[prost(string, tag = "3")]
    pub period: ::prost::alloc::string::String,
    #[prost(float, tag = "4")]
    pub remaining_ratio: f32,
    #[prost(message, optional, tag = "6")]
    pub reset_time: ::core::option::Option<::prost_types::Timestamp>,
    #[prost(string, tag = "7")]
    pub refresh_message: ::prost::alloc::string::String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BucketSnapshot {
    pub id: String,
    pub label: String,
    pub pip: &'static str,
    pub state: &'static str,
    pub remaining_ratio: Option<f32>,
    pub reset_time_unix: i64,
    pub refresh_message: String,
}

impl BucketSnapshot {
    pub fn to_json(&self) -> JsonValue {
        let ratio_val = match self.remaining_ratio {
            Some(r) => JsonValue::Float(r as f64),
            None => JsonValue::Null,
        };
        let status_text = match self.state {
            "disabled" => "Inactive".to_string(),
            "exhausted" => "0%".to_string(),
            "missing" => "Unavailable".to_string(),
            _ => match self.remaining_ratio {
                Some(r) => format!("{:.1}%", (r.clamp(0.0, 1.0)) * 100.0),
                None => "Unavailable".to_string(),
            },
        };
        JsonValue::obj(vec![
            ("id", JsonValue::s(self.id.as_str())),
            ("label", JsonValue::s(self.label.as_str())),
            ("pip", JsonValue::s(self.pip)),
            ("state", JsonValue::s(self.state)),
            ("status", JsonValue::s(status_text)),
            ("remainingRatio", ratio_val),
            ("resetTimeUnix", JsonValue::Int(self.reset_time_unix)),
            ("refreshMessage", JsonValue::s(self.refresh_message.as_str())),
        ])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuotaSnapshot {
    pub mode: &'static str,
    pub connected: bool,
    pub error: Option<String>,
    pub title: String,
    pub pips: String,
    pub gemini_5h: BucketSnapshot,
    pub gemini_weekly: BucketSnapshot,
    pub other_5h: BucketSnapshot,
    pub other_weekly: BucketSnapshot,
    pub fetched_at_unix: i64,
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn ratio_to_pip_and_state(ratio: f32) -> (&'static str, &'static str) {
    if ratio <= 0.0 {
        ("⬛", "exhausted")
    } else if ratio > 0.5 {
        ("🟩", "healthy")
    } else if ratio > 0.2 {
        ("🟨", "warning")
    } else {
        ("🟥", "low")
    }
}

pub fn format_title(pips: &str) -> String {
    format!("Quotas: {}", pips)
}

pub fn find_grpc_bucket(
    resp: &RetrieveUserQuotaSummaryResponse,
    is_gemini: bool,
    is_weekly: bool,
) -> Option<(&QuotaSummaryBucket, String)> {
    if let Some(ref wrapper) = resp.groups {
        for group in &wrapper.groups {
            let g_name = group.display_name.to_lowercase();
            let match_gemini = g_name.contains("gemini") || g_name.contains("primary");

            if match_gemini == is_gemini {
                for bucket in &group.buckets {
                    let b_id = bucket.bucket_id.to_lowercase();
                    let b_period = bucket.period.to_lowercase();
                    let match_weekly = b_id.contains("weekly")
                        || b_id.contains("week")
                        || b_period.contains("weekly")
                        || b_period.contains("week");

                    if match_weekly == is_weekly {
                        return Some((bucket, group.display_name.clone()));
                    }
                }
            }
        }
    }
    None
}

fn build_weekly_bucket(
    id: &str,
    label: &str,
    info: Option<(&QuotaSummaryBucket, String)>,
) -> BucketSnapshot {
    match info {
        Some((bucket, _group_name)) => {
            let ratio = bucket.remaining_ratio.clamp(0.0, 1.0);
            let (pip, state) = ratio_to_pip_and_state(ratio);
            let reset_time_unix = bucket.reset_time.as_ref().map(|t| t.seconds).unwrap_or(0);
            BucketSnapshot {
                id: id.to_string(),
                label: label.to_string(),
                pip,
                state,
                remaining_ratio: Some(ratio),
                reset_time_unix,
                refresh_message: bucket.refresh_message.clone(),
            }
        }
        None => BucketSnapshot {
            id: id.to_string(),
            label: label.to_string(),
            pip: "⬜",
            state: "missing",
            remaining_ratio: None,
            reset_time_unix: 0,
            refresh_message: "No active weekly quota group returned.".to_string(),
        },
    }
}

fn build_5h_bucket(
    id: &str,
    label: &str,
    info: Option<(&QuotaSummaryBucket, String)>,
    parent_weekly: &BucketSnapshot,
) -> BucketSnapshot {
    let parent_exhausted_or_missing = match parent_weekly.remaining_ratio {
        Some(r) => r <= 0.0,
        None => true,
    };

    if parent_exhausted_or_missing {
        let msg = match info {
            Some((bucket, _)) if !bucket.refresh_message.is_empty() => {
                bucket.refresh_message.clone()
            }
            _ => "Inactive because weekly quota is exhausted".to_string(),
        };
        let reset_time_unix = info
            .and_then(|(b, _)| b.reset_time.as_ref().map(|t| t.seconds))
            .unwrap_or(0);
        return BucketSnapshot {
            id: id.to_string(),
            label: label.to_string(),
            pip: "🟦",
            state: "disabled",
            remaining_ratio: None,
            reset_time_unix,
            refresh_message: msg,
        };
    }

    match info {
        Some((bucket, _group_name)) => {
            let ratio = bucket.remaining_ratio.clamp(0.0, 1.0);
            let (pip, state) = ratio_to_pip_and_state(ratio);
            let reset_time_unix = bucket.reset_time.as_ref().map(|t| t.seconds).unwrap_or(0);
            BucketSnapshot {
                id: id.to_string(),
                label: label.to_string(),
                pip,
                state,
                remaining_ratio: Some(ratio),
                reset_time_unix,
                refresh_message: bucket.refresh_message.clone(),
            }
        }
        None => BucketSnapshot {
            id: id.to_string(),
            label: label.to_string(),
            pip: "🟦",
            state: "disabled",
            remaining_ratio: None,
            reset_time_unix: 0,
            refresh_message: "Inactive because weekly quota is exhausted".to_string(),
        },
    }
}

impl QuotaSnapshot {
    pub fn from_grpc(resp: &RetrieveUserQuotaSummaryResponse) -> Self {
        let gemini_weekly = build_weekly_bucket(
            "gemini_weekly",
            "Gemini (Weekly)",
            find_grpc_bucket(resp, true, true),
        );
        let gemini_5h = build_5h_bucket(
            "gemini_5h",
            "Gemini (5h)",
            find_grpc_bucket(resp, true, false),
            &gemini_weekly,
        );
        let other_weekly = build_weekly_bucket(
            "other_weekly",
            "3P Models (Weekly)",
            find_grpc_bucket(resp, false, true),
        );
        let other_5h = build_5h_bucket(
            "other_5h",
            "3P Models (5h)",
            find_grpc_bucket(resp, false, false),
            &other_weekly,
        );
        let pips = format!(
            "{}{}{}{}",
            gemini_5h.pip, gemini_weekly.pip, other_5h.pip, other_weekly.pip
        );
        Self {
            mode: "live",
            connected: true,
            error: None,
            title: format_title(&pips),
            pips,
            gemini_5h,
            gemini_weekly,
            other_5h,
            other_weekly,
            fetched_at_unix: now_unix(),
        }
    }

    pub fn disconnected(error_msg: impl Into<String>) -> Self {
        let err = error_msg.into();
        let make_missing = |id: &str, label: &str| BucketSnapshot {
            id: id.to_string(),
            label: label.to_string(),
            pip: "⬜",
            state: "missing",
            remaining_ratio: None,
            reset_time_unix: 0,
            refresh_message: err.clone(),
        };
        let pips = "⬜⬜⬜⬜".to_string();
        let gemini_5h = make_missing("gemini_5h", "Gemini (5h)");
        let gemini_weekly = make_missing("gemini_weekly", "Gemini (Weekly)");
        let other_5h = make_missing("other_5h", "3P Models (5h)");
        let other_weekly = make_missing("other_weekly", "3P Models (Weekly)");
        Self {
            mode: "live",
            connected: false,
            error: Some(err),
            title: format_title(&pips),
            pips,
            gemini_5h,
            gemini_weekly,
            other_5h,
            other_weekly,
            fetched_at_unix: now_unix(),
        }
    }

    pub fn mock_state(index: usize) -> Self {
        let now = now_unix();
        let (g5_r, gw_r, o5_r, ow_r) = match index % 4 {
            0 => (Some(0.92), Some(0.80), Some(0.85), Some(0.70)),
            1 => (Some(0.88), Some(0.42), Some(0.65), Some(0.12)),
            2 => (Some(0.74), Some(0.18), None, Some(0.0)),
            _ => (None, Some(0.0), None, Some(0.0)),
        };

        let make_bucket = |id: &str, label: &str, ratio: Option<f32>, reset_offset: i64, msg: &str| {
            let Some(r) = ratio else {
                return BucketSnapshot {
                    id: id.to_string(),
                    label: label.to_string(),
                    pip: "🟦",
                    state: "disabled",
                    remaining_ratio: None,
                    reset_time_unix: 0,
                    refresh_message: "Inactive because weekly quota is exhausted".to_string(),
                };
            };
            let (pip, state) = ratio_to_pip_and_state(r);
            BucketSnapshot {
                id: id.to_string(),
                label: label.to_string(),
                pip,
                state,
                remaining_ratio: Some(r),
                reset_time_unix: now + reset_offset,
                refresh_message: msg.to_string(),
            }
        };

        let gemini_5h = make_bucket("gemini_5h", "Gemini (5h)", g5_r, 3 * 3600, "Mock 5-hour Gemini window.");
        let gemini_weekly = make_bucket("gemini_weekly", "Gemini (Weekly)", gw_r, 4 * 86400, "Mock weekly Gemini window.");
        let other_5h = make_bucket("other_5h", "3P Models (5h)", o5_r, 2 * 3600, "Mock 5-hour 3P window.");
        let other_weekly = make_bucket("other_weekly", "3P Models (Weekly)", ow_r, 5 * 86400, "Mock weekly 3P window.");
        let pips = format!(
            "{}{}{}{}",
            gemini_5h.pip, gemini_weekly.pip, other_5h.pip, other_weekly.pip
        );

        Self {
            mode: "mock",
            connected: true,
            error: None,
            title: format_title(&pips),
            pips,
            gemini_5h,
            gemini_weekly,
            other_5h,
            other_weekly,
            fetched_at_unix: now,
        }
    }

    pub fn summary_text(&self) -> String {
        let fmt_b = |b: &BucketSnapshot| match b.state {
            "disabled" => format!("{} {}: Inactive", b.pip, b.label),
            "exhausted" => format!("{} {}: 0% (Exhausted)", b.pip, b.label),
            "missing" => format!("{} {}: Unavailable", b.pip, b.label),
            _ => format!(
                "{} {}: {:.1}%",
                b.pip,
                b.label,
                b.remaining_ratio.unwrap_or(0.0) * 100.0
            ),
        };
        let mut lines = vec![
            self.title.clone(),
            fmt_b(&self.gemini_5h),
            fmt_b(&self.gemini_weekly),
            fmt_b(&self.other_5h),
            fmt_b(&self.other_weekly),
        ];
        if let Some(ref err) = self.error {
            lines.push(format!("Error: {}", err));
        }
        lines.join("\n")
    }

    pub fn to_json(&self, list_changed_count: u64, poll_interval_secs: u64) -> JsonValue {
        let error_val = match &self.error {
            Some(e) => JsonValue::s(e.as_str()),
            None => JsonValue::Null,
        };
        JsonValue::obj(vec![
            ("mode", JsonValue::s(self.mode)),
            ("connected", JsonValue::Bool(self.connected)),
            ("error", error_val),
            ("title", JsonValue::s(self.title.as_str())),
            ("pips", JsonValue::s(self.pips.as_str())),
            (
                "buckets",
                JsonValue::Array(vec![
                    self.gemini_5h.to_json(),
                    self.gemini_weekly.to_json(),
                    self.other_5h.to_json(),
                    self.other_weekly.to_json(),
                ]),
            ),
            ("fetchedAtUnix", JsonValue::Int(self.fetched_at_unix)),
            ("listChangedCount", JsonValue::Int(list_changed_count as i64)),
            ("pollIntervalSecs", JsonValue::Int(poll_interval_secs as i64)),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bucket(id: &str, period: &str, ratio: f32, msg: &str) -> QuotaSummaryBucket {
        QuotaSummaryBucket {
            bucket_id: id.to_string(),
            display_name: String::new(),
            period: period.to_string(),
            remaining_ratio: ratio,
            reset_time: Some(::prost_types::Timestamp {
                seconds: 1_800_000_000,
                nanos: 0,
            }),
            refresh_message: msg.to_string(),
        }
    }

    #[test]
    fn formats_title_with_quotas_prefix_and_correct_pip_order() {
        let resp = RetrieveUserQuotaSummaryResponse {
            groups: Some(QuotaSummaryGroups {
                groups: vec![
                    QuotaSummaryGroup {
                        display_name: "Gemini Models".to_string(),
                        description: String::new(),
                        buckets: vec![
                            make_bucket("gemini-weekly", "weekly", 0.35, "Weekly ok"),
                            make_bucket("gemini-5h", "5h", 0.90, "5h ok"),
                        ],
                    },
                    QuotaSummaryGroup {
                        display_name: "Claude and GPT models".to_string(),
                        description: String::new(),
                        buckets: vec![
                            make_bucket("3p-weekly", "weekly", 0.75, "Weekly ok"),
                            make_bucket("3p-5h", "5h", 0.10, "5h low"),
                        ],
                    },
                ],
            }),
        };

        let snap = QuotaSnapshot::from_grpc(&resp);
        assert_eq!(snap.title, "Quotas: 🟩🟨🟥🟩");
        assert_eq!(snap.gemini_5h.pip, "🟩");
        assert_eq!(snap.gemini_weekly.pip, "🟨");
        assert_eq!(snap.other_5h.pip, "🟥");
        assert_eq!(snap.other_weekly.pip, "🟩");
    }

    #[test]
    fn exhausted_weekly_disables_paired_5h_bucket_even_when_5h_reports_full_or_missing() {
        let resp = RetrieveUserQuotaSummaryResponse {
            groups: Some(QuotaSummaryGroups {
                groups: vec![
                    QuotaSummaryGroup {
                        display_name: "Gemini Models".to_string(),
                        description: String::new(),
                        buckets: vec![
                            make_bucket("gemini-weekly", "weekly", 0.0, "Hit weekly limit"),
                            make_bucket("gemini-5h", "5h", 1.0, "Does not apply"),
                        ],
                    },
                    QuotaSummaryGroup {
                        display_name: "Claude and GPT models".to_string(),
                        description: String::new(),
                        buckets: vec![make_bucket("3p-weekly", "weekly", 0.0, "Hit weekly limit")],
                    },
                ],
            }),
        };

        let snap = QuotaSnapshot::from_grpc(&resp);
        assert_eq!(snap.title, "Quotas: 🟦⬛🟦⬛");
        assert_eq!(snap.gemini_5h.pip, "🟦");
        assert_eq!(snap.gemini_5h.state, "disabled");
        assert_eq!(snap.gemini_weekly.pip, "⬛");
        assert_eq!(snap.gemini_weekly.state, "exhausted");
        assert_eq!(snap.other_5h.pip, "🟦");
        assert_eq!(snap.other_5h.state, "disabled");
        assert_eq!(
            snap.other_5h.refresh_message,
            "Inactive because weekly quota is exhausted"
        );
        assert_eq!(snap.other_weekly.pip, "⬛");
    }

    #[test]
    fn low_active_weekly_keeps_5h_bucket_active() {
        let resp = RetrieveUserQuotaSummaryResponse {
            groups: Some(QuotaSummaryGroups {
                groups: vec![
                    QuotaSummaryGroup {
                        display_name: "Gemini Models".to_string(),
                        description: String::new(),
                        buckets: vec![
                            make_bucket("gemini-weekly", "weekly", 0.15, "Low weekly"),
                            make_bucket("gemini-5h", "5h", 0.80, "Active 5h"),
                        ],
                    },
                    QuotaSummaryGroup {
                        display_name: "Claude and GPT models".to_string(),
                        description: String::new(),
                        buckets: vec![
                            make_bucket("3p-weekly", "weekly", 0.0, "Exhausted"),
                            make_bucket("3p-5h", "5h", 1.0, "Disabled"),
                        ],
                    },
                ],
            }),
        };

        let snap = QuotaSnapshot::from_grpc(&resp);
        assert_eq!(snap.title, "Quotas: 🟩🟥🟦⬛");
        assert_eq!(snap.gemini_5h.pip, "🟩");
        assert_eq!(snap.gemini_5h.state, "healthy");
        assert_eq!(snap.gemini_weekly.pip, "🟥");
        assert_eq!(snap.gemini_weekly.state, "low");
    }

    #[test]
    fn disconnected_snapshot_uses_white_pips() {
        let snap = QuotaSnapshot::disconnected("connection refused");
        assert!(!snap.connected);
        assert_eq!(snap.title, "Quotas: ⬜⬜⬜⬜");
        assert_eq!(snap.gemini_5h.state, "missing");
        assert_eq!(snap.other_weekly.state, "missing");
    }
}
