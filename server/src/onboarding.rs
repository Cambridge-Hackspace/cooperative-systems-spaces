//! Asking a member the onboarding gate holds to finish, and reminding them
//! (#298).
//!
//! The gate (#297) holds a paid-up member at the onboarding tier until they
//! finish the space's course. This module decides what to send them and when:
//! a first email, then reminders every `onboarding_reminder_days`, at most
//! `onboarding_reminder_max` of them, stopping the moment they are no longer
//! held. Nothing is sent unless `[membership] onboarding_emails` is on, and an
//! administrator can read each email, as it will be sent, before turning it on.
//!
//! The decision and the wording are pure, and tested here. Sending goes
//! through [`send_due`], which claims each email in the database before it is
//! sent, so the pass that follows a payment and the daily pass cannot both
//! send the same one.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

use crate::config::AppConfig;
use crate::database::DatabaseManager;
use crate::mail::MailService;
use crate::models::User;

/// Which email a held member is owed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OnboardingMail {
    /// The first: you are a member, finish onboarding to open the doors.
    First,
    /// Reminder `number` of at most `of`.
    Reminder { number: u32, of: u32 },
}

/// The email owed now, or `None`.
///
/// `sent_count` counts every email sent so far, the first included. The first
/// is owed at once; each reminder `every_days` after the email before it; and
/// after `max_reminders` reminders, nothing more.
pub fn mail_due(
    sent_count: i32,
    last_sent_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    every_days: u32,
    max_reminders: u32,
) -> Option<OnboardingMail> {
    if sent_count <= 0 {
        return Some(OnboardingMail::First);
    }
    let reminders_sent = (sent_count - 1) as u32;
    if reminders_sent >= max_reminders {
        return None;
    }
    let last = last_sent_at?;
    (now - last >= Duration::days(i64::from(every_days))).then_some(OnboardingMail::Reminder {
        number: reminders_sent + 1,
        of: max_reminders,
    })
}

/// Whether a member is still in the grace the onboarding launch gave them
/// (#299): their deadline is in the future. The deadline itself is the first
/// moment they are not -- a member is held from it, not after it.
pub fn in_grace(deadline: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    deadline.is_some_and(|d| now < d)
}

/// A deadline as the emails and the pages say it.
pub fn deadline_text(deadline: DateTime<Utc>) -> String {
    deadline.format("%-d %B %Y").to_string()
}

/// Whom the onboarding launch gives grace (#299), from each member's
/// `(id, finished, already given grace)`: those who have not finished the
/// course and were not given grace before. A member who already finished has
/// nothing to be given time for; a second launch never extends a deadline.
pub fn launch_targets(members: &[(uuid::Uuid, bool, bool)]) -> Vec<uuid::Uuid> {
    members
        .iter()
        .filter(|(_, finished, graced)| !finished && !graced)
        .map(|(id, _, _)| *id)
        .collect()
}

/// Where a member goes to finish: the SPA's onboarding page.
pub fn onboarding_link(site_url: &str) -> String {
    format!("{}/onboarding", site_url.trim_end_matches('/'))
}

/// The subject line of `mail`.
pub fn subject(mail: OnboardingMail) -> String {
    match mail {
        OnboardingMail::First => "Sign the membership waiver to activate your access".to_string(),
        OnboardingMail::Reminder { .. } => {
            "Reminder: your door access is waiting on your waiver".to_string()
        }
    }
}

/// The body of `mail`, built from lines joined on purpose, as the other
/// emails are (see `api/auth.rs`): source indentation never reaches a member.
///
/// Each one says plainly that door access waits on it, and where to go. A
/// member in the launch's grace (#299) is told their deadline: their access
/// stands until then, and stops at it until they finish.
pub fn body(site_name: &str, link: &str, mail: OnboardingMail, deadline: Option<&str>) -> String {
    if let Some(by) = deadline {
        let mut lines = vec![
            format!("{site_name} now asks every member to sign the membership waiver."),
            String::new(),
            format!("Your door access carries on as it is until {by}. If the waiver is"),
            "not signed by then, your card stops opening the doors until it is.".to_string(),
        ];
        if let OnboardingMail::Reminder { number, of } = mail {
            lines.extend([String::new(), format!("This is reminder {number} of {of}.")]);
        }
        lines.extend([
            String::new(),
            "It takes a few minutes, here:".to_string(),
            String::new(),
            link.to_string(),
        ]);
        return lines.join("\n");
    }
    let mut lines = match mail {
        OnboardingMail::First => vec![
            format!("Thank you for joining {site_name}. Your membership is paid."),
            String::new(),
            "Before your card opens the doors, please finish onboarding: sign the".to_string(),
            "membership waiver, and anything else the space asks of new members.".to_string(),
        ],
        OnboardingMail::Reminder { number, of } => vec![
            format!("Your {site_name} membership is paid, but your door access is still"),
            "waiting on onboarding: the membership waiver has not been signed.".to_string(),
            String::new(),
            format!("This is reminder {number} of {of}."),
        ],
    };
    lines.extend([
        String::new(),
        "It takes a few minutes, here:".to_string(),
        String::new(),
        link.to_string(),
        String::new(),
        "Your access starts the moment you finish.".to_string(),
    ]);
    lines.join("\n")
}

/// One email as an administrator previews it (#298): exactly what would be
/// sent, for this site.
#[derive(Debug, Clone, Serialize)]
pub struct MailPreview {
    #[serde(flatten)]
    pub mail: OnboardingMail,
    pub subject: String,
    pub body: String,
}

/// The first email and the first reminder, as they would be sent now.
pub fn previews(config: &AppConfig) -> Vec<MailPreview> {
    let link = onboarding_link(&config.site.site_url);
    let max = config.membership.onboarding_reminder_max;
    let mut mails = vec![OnboardingMail::First];
    if max > 0 {
        mails.push(OnboardingMail::Reminder { number: 1, of: max });
    }
    mails
        .into_iter()
        .map(|mail| MailPreview {
            mail,
            subject: subject(mail),
            body: body(&config.site.site_name, &link, mail, None),
        })
        .collect()
}

/// Send `user` the email they are owed, if any, and if onboarding mail is on.
/// Returns what was sent.
///
/// The email is claimed first -- the row's count moved on only if it still
/// reads what this pass read -- so two passes cannot both send it; a failed
/// send gives the claim back, so the next pass tries again.
pub async fn send_due(
    db: &DatabaseManager,
    mail: &MailService,
    config: &AppConfig,
    user: &User,
) -> Result<Option<OnboardingMail>, String> {
    let m = &config.membership;
    if !m.onboarding_required || !m.onboarding_emails {
        return Ok(None);
    }
    let Some((_, last_sent_at, sent_count)) =
        db.onboarding_reminder(user.id).map_err(|e| e.to_string())?
    else {
        return Ok(None); // not held
    };
    let now = Utc::now();
    let Some(due) = mail_due(
        sent_count,
        last_sent_at,
        now,
        m.onboarding_reminder_days,
        m.onboarding_reminder_max,
    ) else {
        return Ok(None);
    };
    if !db
        .claim_onboarding_mail(user.id, sent_count, now)
        .map_err(|e| e.to_string())?
    {
        return Ok(None); // another pass sent it
    }
    let link = onboarding_link(&config.site.site_url);
    let deadline = db
        .onboarding_grace_deadline(user.id)
        .map_err(|e| e.to_string())?
        .filter(|d| in_grace(Some(*d), now))
        .map(deadline_text);
    let text = body(&config.site.site_name, &link, due, deadline.as_deref());
    if let Err(e) = mail.send(&user.email, &subject(due), &text).await {
        db.unclaim_onboarding_mail(user.id, sent_count, last_sent_at)
            .map_err(|e| e.to_string())?;
        return Err(format!("onboarding email to {} failed: {e}", user.email));
    }
    Ok(Some(due))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2027, 1, day, 12, 0, 0).unwrap()
    }

    fn due(sent: i32, last: Option<u32>, now: u32) -> Option<OnboardingMail> {
        mail_due(sent, last.map(at), at(now), 7, 4)
    }

    #[test]
    fn the_first_email_is_owed_at_once() {
        assert_eq!(due(0, None, 1), Some(OnboardingMail::First));
    }

    #[test]
    fn a_reminder_waits_the_interval_after_the_email_before_it() {
        // First sent on the 1st: nothing on the 7th, reminder 1 on the 8th.
        assert_eq!(due(1, Some(1), 7), None);
        assert_eq!(
            due(1, Some(1), 8),
            Some(OnboardingMail::Reminder { number: 1, of: 4 })
        );
        // Measured from the last email, not the first.
        assert_eq!(due(2, Some(8), 14), None);
        assert_eq!(
            due(2, Some(8), 15),
            Some(OnboardingMail::Reminder { number: 2, of: 4 })
        );
    }

    #[test]
    fn the_reminders_stop_at_the_cap() {
        // The first and four reminders sent: nothing more, however long.
        assert_eq!(
            due(4, Some(22), 29),
            Some(OnboardingMail::Reminder { number: 4, of: 4 })
        );
        assert_eq!(due(5, Some(29), 30), None);
        assert_eq!(
            mail_due(5, Some(at(1)), at(1) + Duration::days(365), 7, 4),
            None
        );
    }

    #[test]
    fn no_reminders_means_the_first_email_only() {
        assert_eq!(mail_due(0, None, at(1), 7, 0), Some(OnboardingMail::First));
        assert_eq!(mail_due(1, Some(at(1)), at(30), 7, 0), None);
    }

    #[test]
    fn a_sent_email_with_no_time_owes_nothing() {
        // The table refuses this shape; the decision does not invent a date.
        assert_eq!(due(1, None, 30), None);
    }

    #[test]
    fn every_email_says_the_doors_wait_and_where_to_go() {
        let link = onboarding_link("https://space.example/");
        assert_eq!(link, "https://space.example/onboarding");
        for mail in [
            OnboardingMail::First,
            OnboardingMail::Reminder { number: 2, of: 4 },
        ] {
            let text = body("Example Space", &link, mail, None);
            assert!(text.contains(&link), "{text}");
            assert!(text.contains("door"), "{text}");
            assert!(text.contains("waiver"), "{text}");
            assert!(text.contains("Example Space"), "{text}");
            // Finishing opens the doors at once (#297), and the email says so.
            assert!(text.contains("the moment you finish"), "{text}");
            // Lines are written, not indented by the source.
            assert!(text.lines().all(|l| !l.starts_with(' ')), "{text}");
        }
        let reminder = body(
            "S",
            &link,
            OnboardingMail::Reminder { number: 2, of: 4 },
            None,
        );
        assert!(reminder.contains("reminder 2 of 4"), "{reminder}");
        assert_ne!(
            subject(OnboardingMail::First),
            subject(OnboardingMail::Reminder { number: 1, of: 4 })
        );
    }

    #[test]
    fn the_launch_gives_grace_to_those_who_have_not_finished_and_have_none() {
        let id = uuid::Uuid::from_u128;
        let members = [
            (id(1), false, false), // unsigned: given grace
            (id(2), true, false),  // already finished: nothing to wait for
            (id(3), false, true),  // given grace before: not extended
            (id(4), true, true),
            (id(5), false, false),
        ];
        assert_eq!(launch_targets(&members), vec![id(1), id(5)]);
        assert!(launch_targets(&[]).is_empty());
    }

    #[test]
    fn grace_lasts_until_the_deadline_and_not_at_it() {
        let deadline = at(10);
        assert!(in_grace(Some(deadline), at(9)));
        assert!(in_grace(Some(deadline), deadline - Duration::seconds(1)));
        assert!(!in_grace(Some(deadline), deadline));
        assert!(!in_grace(Some(deadline), at(11)));
        // No launch grace: never in it.
        assert!(!in_grace(None, at(1)));
    }

    #[test]
    fn a_member_in_grace_is_told_their_deadline_and_what_happens_at_it() {
        let link = onboarding_link("https://space.example");
        let by = deadline_text(at(10));
        assert_eq!(by, "10 January 2027");
        for mail in [
            OnboardingMail::First,
            OnboardingMail::Reminder { number: 1, of: 4 },
        ] {
            let text = body("Example Space", &link, mail, Some(&by));
            assert!(text.contains("until 10 January 2027"), "{text}");
            assert!(text.contains("stops opening the doors"), "{text}");
            assert!(text.contains(&link), "{text}");
            assert!(text.contains("waiver"), "{text}");
            assert!(text.lines().all(|l| !l.starts_with(' ')), "{text}");
            // Not the new member's wording: their dues are not news.
            assert!(!text.contains("Thank you for joining"), "{text}");
        }
        let reminder = body(
            "S",
            &link,
            OnboardingMail::Reminder { number: 3, of: 4 },
            Some(&by),
        );
        assert!(reminder.contains("reminder 3 of 4"), "{reminder}");
    }

    #[test]
    fn the_preview_is_the_first_email_and_a_reminder_unless_there_are_none() {
        let mut config = AppConfig::default();
        config.site.site_url = "https://space.example".to_string();
        let p = previews(&config);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].mail, OnboardingMail::First);
        assert_eq!(
            p[0].body,
            body(
                &config.site.site_name,
                "https://space.example/onboarding",
                OnboardingMail::First,
                None
            )
        );
        assert_eq!(p[1].mail, OnboardingMail::Reminder { number: 1, of: 4 });

        config.membership.onboarding_reminder_max = 0;
        assert_eq!(previews(&config).len(), 1);
    }
}
