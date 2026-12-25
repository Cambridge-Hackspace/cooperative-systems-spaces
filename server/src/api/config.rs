use axum::{extract::State, response::Json, routing::get, Router};
use serde::{Deserialize, Serialize};

use crate::{
    api::{errors::ApiError, responses::ApiResponse},
    config::{BillingMode, LinkLocation, MembershipPeriod, ToolCategoryMapping},
    AppState,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicRegistrationChallengeConfig {
    pub enabled: bool,
    pub hint: String,
    pub throttle_enabled: bool,
    pub terms_of_service_checkbox: bool,
    pub terms_of_service_md: String,
    pub recaptcha_enabled: bool,
    pub recaptcha_site_key: String,
    // Note: We don't expose the actual phrase, max attempts, lockout duration, or reCAPTCHA secret key for security
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicToolConfig {
    pub tool_categories: Vec<ToolCategoryMapping>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicHomepageLinksConfig {
    pub view_my_profile: bool,
    pub browse_tools: bool,
    pub admin_panel: bool,
    pub wiki: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicSiteConfig {
    pub site_name: String,
    /// Org abbreviation for compact labels; empty falls back to `site_name`.
    pub site_short_name: String,
    pub homepage_links: PublicHomepageLinksConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicPagesConfig {
    pub wiki_enabled: bool,
    pub wiki_link: LinkLocation,
    pub site_enabled: bool,
    pub site_link: LinkLocation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicThemeConfig {
    pub primary_color: String,
    pub secondary_color: String,
    pub accent_color: String,
    pub background_color: String,
    pub text_color: String,
    pub logo_url: Option<String>,
    pub favicon_url: Option<String>,
    pub dark_mode_enabled: bool,
    /// `[theme] default_theme`, passed on only when it names a theme a member
    /// could choose (#305). "system" is that choice's absence, so it is not
    /// passed on either.
    pub default_theme: Option<String>,
}

/// `[branding]` as the SPA sees it (#304). Only links with an http(s) URL or
/// a mailto are passed on: the SPA renders them as anchors, and a
/// `javascript:` URL in a config file is not something to hand a browser.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicBrandingConfig {
    pub contact_email: String,
    pub links: Vec<crate::config::BrandLink>,
}

fn public_brand_links(links: &[crate::config::BrandLink]) -> Vec<crate::config::BrandLink> {
    links
        .iter()
        .filter(|l| {
            let u = l.url.trim().to_ascii_lowercase();
            !l.label.trim().is_empty()
                && (u.starts_with("https://")
                    || u.starts_with("http://")
                    || u.starts_with("mailto:"))
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicDoorsConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicCalendarConfig {
    pub enabled: bool,
    /// The space's timezone, as an IANA name.
    ///
    /// Event times are rendered in it rather than in the viewer's own zone:
    /// the events happen in one building, and a member reading the page from a
    /// hotel in Berlin wants to know when to turn up in Cambridge, not what
    /// their phone would call that instant.
    pub timezone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicGroupsioConfig {
    pub enabled: bool,
}

/// Whether the cmi5 training modules are on (#306): the SPA builds its "My
/// Modules" and "Training Modules" entries and pages from this, so a server
/// with `[cmi5] enabled = false` shows neither instead of pages whose every
/// request is refused.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicCmi5Config {
    pub enabled: bool,
}

/// Membership facts the SPA needs to render the billing card. No secrets: the
/// checkout/portal flow mints hosted URLs server-side, so not even a publishable
/// key is exposed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicMembershipConfig {
    pub enabled: bool,
    /// Whether online (Stripe) payment is available on top of the module.
    pub stripe_enabled: bool,
    pub currency: String,
    pub due_amount: String,
    pub due_period: MembershipPeriod,
    pub plan_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicToolGuardConfig {
    pub enabled: bool,
    /// Name of the profile field that holds the user's RFID/NFC card id —
    /// clients need this to know where to write a scanned UID.
    pub profile_field: String,
}

/// The authentication facts a signed-out visitor legitimately needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicAuthConfig {
    /// Whether to offer account recovery at all.
    ///
    /// Both halves, ANDed. `password_reset_enabled` is the operator's intent
    /// and `email.enabled` is whether it can be carried out; the shipped
    /// defaults are true and false respectively, so the pair out of the box is
    /// "wanted but impossible". Sending the raw flag would put a link on the
    /// login page to an endpoint that answers 403 -- the same promise without a
    /// product that this whole feature exists to stop making.
    pub password_reset_enabled: bool,
    /// Whether a new account must confirm its address before signing in, so
    /// the registration page can say so before somebody waits for a login that
    /// will not work.
    pub require_email_verification: bool,
}

/// Metered tool-billing facts the SPA needs (to show balance/holds and label
/// charges). No secrets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicToolBillingConfig {
    pub enabled: bool,
    pub billing_mode: BillingMode,
    pub currency: String,
}

/// Whether the visitor kiosk is on (#256): the admin screen for its
/// documents is shown only then.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicVisitorsConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicConfig {
    pub auth: PublicAuthConfig,
    pub registration_challenge: PublicRegistrationChallengeConfig,
    pub tools: PublicToolConfig,
    pub site: PublicSiteConfig,
    pub pages: PublicPagesConfig,
    pub theme: PublicThemeConfig,
    pub branding: PublicBrandingConfig,
    pub doors: PublicDoorsConfig,
    pub calendar: PublicCalendarConfig,
    pub toolguard: PublicToolGuardConfig,
    pub groupsio: PublicGroupsioConfig,
    pub membership: PublicMembershipConfig,
    pub tool_billing: PublicToolBillingConfig,
    pub visitors: PublicVisitorsConfig,
    pub cmi5: PublicCmi5Config,
}

/// The configured default theme, if it is one a member could choose (#305).
fn public_default_theme(configured: Option<&str>) -> Option<String> {
    let name = configured?.trim();
    (name != "system" && crate::api::users::VALID_THEMES.contains(&name)).then(|| name.to_string())
}

fn build_public_config(state: &AppState) -> PublicConfig {
    let config = state.config_manager.get_config();
    PublicConfig {
        auth: PublicAuthConfig {
            password_reset_enabled: config.auth.password_reset_enabled && config.email.enabled,
            require_email_verification: config.auth.require_email_verification,
        },
        registration_challenge: PublicRegistrationChallengeConfig {
            enabled: config.registration_challenge.enabled,
            hint: config.registration_challenge.hint.clone(),
            throttle_enabled: config.registration_challenge.throttle_enabled,
            terms_of_service_checkbox: config.registration_challenge.terms_of_service_checkbox,
            terms_of_service_md: config.registration_challenge.terms_of_service_md.clone(),
            recaptcha_enabled: config.registration_challenge.recaptcha_enabled,
            recaptcha_site_key: config.registration_challenge.recaptcha_site_key.clone(),
        },
        tools: PublicToolConfig {
            tool_categories: config.tools.tool_categories.clone(),
        },
        site: PublicSiteConfig {
            site_name: config.site.site_name.clone(),
            site_short_name: config.site.site_short_name.clone(),
            homepage_links: PublicHomepageLinksConfig {
                view_my_profile: config.site.homepage_links.view_my_profile,
                browse_tools: config.site.homepage_links.browse_tools,
                admin_panel: config.site.homepage_links.admin_panel,
                wiki: config.site.homepage_links.wiki,
            },
        },
        pages: PublicPagesConfig {
            wiki_enabled: config.pages.wiki_repo.is_some(),
            wiki_link: config.pages.wiki_link.clone(),
            site_enabled: config.pages.site_repo.is_some(),
            site_link: config.pages.site_link.clone(),
        },
        theme: PublicThemeConfig {
            primary_color: config.theme.primary_color.clone(),
            secondary_color: config.theme.secondary_color.clone(),
            accent_color: config.theme.accent_color.clone(),
            background_color: config.theme.background_color.clone(),
            text_color: config.theme.text_color.clone(),
            logo_url: config.theme.logo_url.clone(),
            favicon_url: config.theme.favicon_url.clone(),
            dark_mode_enabled: config.theme.dark_mode_enabled,
            default_theme: public_default_theme(config.theme.default_theme.as_deref()),
        },
        branding: PublicBrandingConfig {
            contact_email: config.branding.contact_email.trim().to_string(),
            links: public_brand_links(&config.branding.links),
        },
        doors: PublicDoorsConfig {
            enabled: config.door.enabled,
        },
        calendar: PublicCalendarConfig {
            enabled: config.calendar.enabled,
            timezone: config.site.timezone.clone(),
        },
        toolguard: PublicToolGuardConfig {
            enabled: config.toolguard.enabled,
            profile_field: config.toolguard.profile_field.clone(),
        },
        groupsio: PublicGroupsioConfig {
            enabled: config.groupsio.enabled,
        },
        membership: PublicMembershipConfig {
            enabled: config.membership.enabled,
            stripe_enabled: config.stripe.enabled,
            currency: config.membership.currency.clone(),
            due_amount: config.membership.due_amount.clone(),
            due_period: config.membership.due_period,
            plan_name: config.membership.plan_name.clone(),
        },
        tool_billing: PublicToolBillingConfig {
            enabled: config.tool_billing.enabled,
            billing_mode: config.tool_billing.billing_mode,
            currency: config.tool_billing.currency.clone(),
        },
        visitors: PublicVisitorsConfig {
            enabled: config.visitors.enabled,
        },
        cmi5: PublicCmi5Config {
            enabled: config.cmi5.enabled,
        },
    }
}

pub fn config_routes() -> Router<AppState> {
    Router::new()
        .route("/registration", get(get_registration_config))
        .route("/tools", get(get_tools_config))
        .route("/public", get(get_public_config))
}

/// Get public registration configuration
async fn get_registration_config(
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<PublicConfig>>, ApiError> {
    Ok(Json(ApiResponse::success(build_public_config(&state))))
}

/// Get public tools configuration
async fn get_tools_config(
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<PublicToolConfig>>, ApiError> {
    let config = state.config_manager.get_config();
    let tools_config = PublicToolConfig {
        tool_categories: config.tools.tool_categories.clone(),
    };

    Ok(Json(ApiResponse::success(tools_config)))
}

/// Get all public configuration
async fn get_public_config(
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<PublicConfig>>, ApiError> {
    Ok(Json(ApiResponse::success(build_public_config(&state))))
}

#[cfg(test)]
mod tests {
    use super::{public_brand_links, public_default_theme};
    use crate::config::BrandLink;

    fn link(label: &str, url: &str) -> BrandLink {
        BrandLink {
            label: label.to_string(),
            url: url.to_string(),
        }
    }

    #[test]
    fn only_web_and_mail_links_reach_the_browser_in_their_order() {
        let given = vec![
            link("Events", "https://example.org/events"),
            link("Script", "javascript:alert(1)"),
            link("Shouting", "  JavaScript:alert(1)"),
            link("Mail", "mailto:hello@example.org"),
            link("", "https://example.org/unlabelled"),
            link("Data", "data:text/html,hi"),
            link("Plain", "http://example.org/"),
            link("Relative", "/somewhere"),
        ];
        let kept: Vec<String> = public_brand_links(&given)
            .into_iter()
            .map(|l| l.label)
            .collect();
        assert_eq!(kept, vec!["Events", "Mail", "Plain"]);
    }

    #[test]
    fn an_absent_branding_block_parses_to_nothing_shown() {
        let cfg: crate::config::BrandingConfig = toml::from_str("").unwrap();
        assert!(cfg.contact_email.is_empty());
        assert!(cfg.links.is_empty());
        let cfg: crate::config::BrandingConfig = toml::from_str(
            "contact_email = \"a@b.c\"\n[[links]]\nlabel = \"Events\"\nurl = \"https://e.example\"\n",
        )
        .unwrap();
        assert_eq!(cfg.links, vec![link("Events", "https://e.example")]);
    }

    #[test]
    fn only_a_theme_a_member_could_choose_becomes_the_default() {
        assert_eq!(
            public_default_theme(Some("workshop")).as_deref(),
            Some("workshop")
        );
        assert_eq!(
            public_default_theme(Some(" css-dark ")).as_deref(),
            Some("css-dark")
        );
        // A typo, a theme nobody compiled, and "system" (the absence of a
        // choice) all leave each device to its own light/dark setting.
        assert_eq!(public_default_theme(Some("workshp")), None);
        assert_eq!(public_default_theme(Some("system")), None);
        assert_eq!(public_default_theme(Some("")), None);
        assert_eq!(public_default_theme(None), None);
    }

    #[test]
    fn a_theme_block_without_a_default_still_parses() {
        // Prod's [theme] block predates default_theme; it must keep loading.
        let cfg: crate::config::ThemeConfig = toml::from_str(
            "primary_color = \"#ffd966\"\nsecondary_color = \"#6c757d\"\n\
             accent_color = \"#28a745\"\nbackground_color = \"#ffffff\"\n\
             text_color = \"#212529\"\ndark_mode_enabled = true\n",
        )
        .unwrap();
        assert_eq!(cfg.default_theme, None);
        let cfg: crate::config::ThemeConfig = toml::from_str(
            "primary_color = \"#ffd966\"\nsecondary_color = \"#6c757d\"\n\
             accent_color = \"#28a745\"\nbackground_color = \"#ffffff\"\n\
             text_color = \"#212529\"\ndark_mode_enabled = true\n\
             default_theme = \"workshop\"\n",
        )
        .unwrap();
        assert_eq!(cfg.default_theme.as_deref(), Some("workshop"));
    }
}
