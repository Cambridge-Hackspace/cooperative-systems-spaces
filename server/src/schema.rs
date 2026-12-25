// @generated automatically by Diesel CLI.

pub mod sql_types {
    #[derive(serde::Serialize, serde::Deserialize, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "assessment_type"))]
    pub struct AssessmentType;

    #[derive(
        serde::Serialize,
        serde::Deserialize,
        diesel::sql_types::SqlType,
        diesel::query_builder::QueryId,
    )]
    #[diesel(postgres_type(name = "card_status"))]
    pub struct CardStatus;

    #[derive(serde::Serialize, serde::Deserialize, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "space_device_platform"))]
    pub struct SpaceDevicePlatform;

    #[derive(serde::Serialize, serde::Deserialize, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "ledger_entry_type"))]
    pub struct LedgerEntryType;

    #[derive(serde::Serialize, serde::Deserialize, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "tool_category"))]
    pub struct ToolCategory;

    #[derive(serde::Serialize, serde::Deserialize, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "tool_status"))]
    pub struct ToolStatus;

    #[derive(serde::Serialize, serde::Deserialize, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "training_status"))]
    pub struct TrainingStatus;
}

diesel::table! {
    audit_event_types (name) {
        name -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::LedgerEntryType;

    membership_ledger (id) {
        id -> Uuid,
        user_id -> Uuid,
        entry_type -> LedgerEntryType,
        amount -> Numeric,
        currency -> Text,
        occurred_at -> Timestamptz,
        description -> Nullable<Text>,
        external_reference -> Nullable<Text>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    membership_dues_overrides (id) {
        id -> Uuid,
        user_id -> Uuid,
        kind -> Text,
        amount -> Nullable<Numeric>,
        reason -> Text,
        set_by -> Nullable<Uuid>,
        ends_at -> Nullable<Timestamptz>,
        revoked_at -> Nullable<Timestamptz>,
        revoked_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    membership_plan_roles (plan_id, role_id) {
        plan_id -> Uuid,
        role_id -> Uuid,
    }
}

diesel::table! {
    membership_automation_rules (id) {
        id -> Uuid,
        scope_kind -> Text,
        scope_id -> Nullable<Uuid>,
        kind -> Text,
        mode -> Text,
        updated_by -> Nullable<Uuid>,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    onboarding_grace (user_id) {
        user_id -> Uuid,
        deadline -> Timestamptz,
        granted_at -> Timestamptz,
    }
}

diesel::table! {
    onboarding_reminders (user_id) {
        user_id -> Uuid,
        held_since -> Timestamptz,
        last_sent_at -> Nullable<Timestamptz>,
        sent_count -> Int4,
    }
}

diesel::table! {
    membership_role_proposals (id) {
        id -> Uuid,
        user_id -> Uuid,
        change_key -> Text,
        kind -> Text,
        from_role -> Nullable<Text>,
        to_role -> Nullable<Text>,
        role_id -> Nullable<Uuid>,
        reason -> Text,
        status -> Text,
        suppresses -> Bool,
        first_seen_at -> Timestamptz,
        last_seen_at -> Timestamptz,
        resolved_at -> Nullable<Timestamptz>,
        resolved_by -> Nullable<Uuid>,
    }
}

diesel::table! {
    membership_plan_prices (price_id) {
        price_id -> Text,
        plan_id -> Uuid,
        is_checkout -> Bool,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    membership_plans (id) {
        id -> Uuid,
        name -> Text,
        description -> Text,
        due_amount -> Numeric,
        due_period -> Text,
        lapsed_role -> Text,
        offered -> Bool,
        is_default -> Bool,
        archived_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        member_role -> Text,
    }
}

diesel::table! {
    membership_sync_runs (id) {
        id -> Uuid,
        started_at -> Timestamptz,
        finished_at -> Timestamptz,
        users_checked -> Int4,
        dues_charged -> Int4,
        lapsed -> Int4,
        errors -> Int4,
        ok -> Bool,
        error -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    groupsio_sync_runs (id) {
        id -> Uuid,
        started_at -> Timestamptz,
        finished_at -> Timestamptz,
        added -> Int4,
        removed -> Int4,
        opted_out -> Int4,
        ok -> Bool,
        error -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    audit_logs (id) {
        id -> Uuid,
        event_type -> Text,
        user_id -> Nullable<Uuid>,
        actor_id -> Nullable<Uuid>,
        event_data -> Jsonb,
        ip_address -> Nullable<Text>,
        user_agent -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    space_device_auth (id) {
        id -> Uuid,
        device_id -> Uuid,
        #[max_length = 255]
        auth_token -> Varchar,
        created_at -> Timestamptz,
        command_key_sealed -> Nullable<Bytea>,
        command_key_nonce -> Nullable<Bytea>,
    }
}

diesel::table! {
    space_device_auth_requests (id) {
        id -> Uuid,
        device_code -> Text,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::SpaceDevicePlatform;

    space_devices (id) {
        id -> Uuid,
        #[max_length = 255]
        name -> Varchar,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        deleted_at -> Nullable<Timestamptz>,
        last_seen_at -> Nullable<Timestamptz>,
        #[max_length = 17]
        mac_address -> Varchar,
        #[max_length = 50]
        software_version -> Varchar,
        #[max_length = 15]
        ipv4_address -> Nullable<Varchar>,
        #[max_length = 45]
        ipv6_address -> Nullable<Varchar>,
        uptime -> Int8,
        platform -> SpaceDevicePlatform,
        place_id -> Nullable<Uuid>,
        capabilities -> Jsonb,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ToolStatus;

    tool_events (id) {
        id -> Uuid,
        tool_id -> Uuid,
        event_type -> Varchar,
        old_status -> Nullable<ToolStatus>,
        new_status -> Nullable<ToolStatus>,
        user_id -> Nullable<Uuid>,
        actor_id -> Nullable<Uuid>,
        notes -> Nullable<Text>,
        scan_data -> Nullable<Jsonb>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    tool_training_types (id) {
        id -> Uuid,
        tool_id -> Uuid,
        training_name -> Varchar,
        description -> Nullable<Text>,
        expires_after_days -> Nullable<Int4>,
        created_by -> Uuid,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    resources (id) {
        id -> Uuid,
        kind -> Text,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        session_profile -> Text,
        identify_member -> Bool,
        sign_in_app -> Nullable<Uuid>,
        second_factor -> Text,
        require_signed -> Bool,
        default_effect -> Text,
    }
}

diesel::table! {
    resource_sessions (id) {
        id -> Uuid,
        resource_id -> Uuid,
        user_id -> Nullable<Uuid>,
        device_id -> Nullable<Uuid>,
        opened_at -> Timestamptz,
        closed_at -> Nullable<Timestamptz>,
        closed_by -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::ToolCategory;
    use super::sql_types::ToolStatus;

    tools (id) {
        id -> Uuid,
        name -> Varchar,
        description -> Nullable<Text>,
        category -> ToolCategory,
        status -> ToolStatus,
        barcode -> Nullable<Varchar>,
        serial_number -> Nullable<Varchar>,
        location -> Nullable<Varchar>,
        purchase_date -> Nullable<Date>,
        purchase_price -> Nullable<Numeric>,
        maintenance_notes -> Nullable<Text>,
        requires_training -> Bool,
        created_by -> Uuid,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        external_id -> Nullable<Varchar>,
        place_id -> Nullable<Uuid>,
        schedule_id -> Nullable<Uuid>,
        usage_flat_fee -> Nullable<Numeric>,
        usage_rate_per_min -> Nullable<Numeric>,
        usage_max_session_minutes -> Nullable<Int4>,
        receptacle_id -> Nullable<Uuid>,
        usage_basis -> Text,
    }
}

diesel::table! {
    power_circuits (id) {
        id -> Uuid,
        #[max_length = 120]
        breaker_label -> Varchar,
        voltage_rating -> Int4,
        amperage_limit -> Numeric,
        parent_circuit_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        locked_out -> Bool,
        lockout_reason -> Nullable<Text>,
        lockout_source -> Nullable<Text>,
        locked_out_at -> Nullable<Timestamptz>,
        locked_out_by -> Nullable<Uuid>,
    }
}

diesel::table! {
    power_outlets (id) {
        id -> Uuid,
        circuit_id -> Uuid,
        place_id -> Uuid,
        #[max_length = 120]
        label -> Varchar,
        location -> Nullable<Text>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    power_receptacles (id) {
        id -> Uuid,
        outlet_id -> Uuid,
        #[max_length = 120]
        label -> Varchar,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    tool_power_state (tool_id) {
        tool_id -> Uuid,
        last_draw_amps -> Nullable<Numeric>,
        last_voltage -> Nullable<Numeric>,
        reported_max_voltage -> Nullable<Numeric>,
        reported_amperage_limit -> Nullable<Numeric>,
        last_reported_at -> Timestamptz,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        locked_out -> Bool,
        lockout_reason -> Nullable<Text>,
        locked_out_at -> Nullable<Timestamptz>,
        last_relay_on -> Nullable<Bool>,
        power_evidence_since -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    tool_usage_sessions (id) {
        id -> Uuid,
        tool_id -> Uuid,
        user_id -> Uuid,
        started_at -> Timestamptz,
        ended_at -> Nullable<Timestamptz>,
        hold_amount -> Numeric,
        reported_seconds -> Nullable<Numeric>,
        charged_amount -> Nullable<Numeric>,
        status -> Text,
        ledger_entry_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        rate_flat_fee -> Nullable<Numeric>,
        rate_per_min -> Nullable<Numeric>,
        tier_id -> Nullable<Uuid>,
        source_reference -> Nullable<Text>,
        reported_active_seconds -> Nullable<Numeric>,
        reported_sensed_seconds -> Nullable<Numeric>,
        reported_unsensed_seconds -> Nullable<Numeric>,
    }
}

diesel::table! {
    tool_rate_tiers (id) {
        id -> Uuid,
        tool_id -> Uuid,
        #[max_length = 120]
        name -> Varchar,
        flat_fee -> Nullable<Numeric>,
        rate_per_min -> Nullable<Numeric>,
        max_session_minutes -> Nullable<Int4>,
        active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    tool_tier_assignments (id) {
        id -> Uuid,
        user_id -> Uuid,
        tool_id -> Uuid,
        tier_id -> Uuid,
        assigned_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    training_instructors (id) {
        id -> Uuid,
        user_id -> Uuid,
        training_step_id -> Uuid,
        certified_by -> Uuid,
        certified_at -> Timestamptz,
        expires_at -> Nullable<Timestamptz>,
        notes -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    training_prerequisites (id) {
        id -> Uuid,
        training_step_id -> Uuid,
        prerequisite_step_id -> Uuid,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::AssessmentType;

    training_steps (id) {
        id -> Uuid,
        tool_id -> Nullable<Uuid>,
        step_number -> Int4,
        step_name -> Varchar,
        description -> Nullable<Text>,
        training_materials_url -> Nullable<Text>,
        requires_assessment -> Bool,
        assessment_type -> Nullable<AssessmentType>,
        duration_minutes -> Nullable<Int4>,
        expires_after_days -> Nullable<Int4>,
        created_by -> Uuid,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        self_attestable -> Bool,
        course -> Text,
        kind -> Text,
        signature_methods -> Text,
    }
}

diesel::table! {
    training_step_documents (training_step_id, document_id) {
        training_step_id -> Uuid,
        document_id -> Uuid,
        position -> Int4,
    }
}

diesel::table! {
    member_signatures (id) {
        id -> Uuid,
        user_id -> Uuid,
        training_step_id -> Nullable<Uuid>,
        document_id -> Uuid,
        version_id -> Uuid,
        sha256 -> Text,
        method -> Text,
        typed_name -> Nullable<Text>,
        drawing_png -> Nullable<Bytea>,
        ip -> Nullable<Text>,
        user_agent -> Nullable<Text>,
        signed_at -> Timestamptz,
    }
}

diesel::table! {
    training_waivers (id) {
        id -> Uuid,
        user_id -> Uuid,
        tool_id -> Uuid,
        reason -> Text,
        waived_by -> Nullable<Uuid>,
        waived_at -> Timestamptz,
        expires_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    user_tool_training (id) {
        id -> Uuid,
        user_id -> Uuid,
        training_type_id -> Uuid,
        trainer_id -> Uuid,
        trained_at -> Timestamptz,
        expires_at -> Nullable<Timestamptz>,
        notes -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::TrainingStatus;

    user_training_progress (id) {
        id -> Uuid,
        user_id -> Uuid,
        training_step_id -> Uuid,
        status -> TrainingStatus,
        instructor_id -> Nullable<Uuid>,
        started_at -> Nullable<Timestamptz>,
        completed_at -> Nullable<Timestamptz>,
        expires_at -> Nullable<Timestamptz>,
        assessment_score -> Nullable<Int4>,
        notes -> Nullable<Text>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        acknowledged_materials_url -> Nullable<Text>,
    }
}

diesel::table! {
    webhook_auth_headers (id) {
        id -> Uuid,
        #[max_length = 255]
        name -> Varchar,
        #[max_length = 255]
        header_name -> Varchar,
        header_value -> Text,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    webhooks (id) {
        id -> Uuid,
        #[max_length = 255]
        name -> Varchar,
        url -> Text,
        enabled -> Bool,
        signing_secret -> Text,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        format -> Text,
    }
}

diesel::table! {
    webhook_event_subscriptions (id) {
        id -> Uuid,
        webhook_id -> Uuid,
        event_type -> Text,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    webhook_auth_links (id) {
        id -> Uuid,
        webhook_id -> Uuid,
        auth_header_id -> Uuid,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    webhook_deliveries (id) {
        id -> Uuid,
        webhook_id -> Uuid,
        audit_log_id -> Nullable<Uuid>,
        event_type -> Text,
        attempt -> Int4,
        success -> Bool,
        status_code -> Nullable<Int4>,
        response_body -> Nullable<Text>,
        error -> Nullable<Text>,
        request_payload -> Nullable<Jsonb>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::CardStatus;

    user_cards (id) {
        id -> Uuid,
        user_id -> Uuid,
        code_encrypted -> Nullable<Bytea>,
        code_nonce -> Nullable<Bytea>,
        code_bidx -> Nullable<Bytea>,
        code_wire_digest -> Nullable<Bytea>,
        status -> CardStatus,
        last_used_at -> Nullable<Timestamptz>,
        issued_at -> Timestamptz,
        disabled_at -> Nullable<Timestamptz>,
        released_at -> Nullable<Timestamptz>,
        disabled_reason -> Nullable<Text>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    users (id) {
        id -> Uuid,
        username -> Varchar,
        email -> Varchar,
        password_hash -> Varchar,
        full_name -> Varchar,
        is_active -> Bool,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        profile -> Jsonb,
        meta -> Jsonb,
        mfa_enrolled_at -> Nullable<Timestamptz>,
        email_verified_at -> Nullable<Timestamptz>,
        mailing_list_opt_out_at -> Nullable<Timestamptz>,
        membership_next_due_at -> Nullable<Timestamptz>,
        token_version -> Int4,
        membership_plan_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    alert_heartbeat_runs (id) {
        id -> Uuid,
        started_at -> Timestamptz,
        finished_at -> Timestamptz,
        alerts_raised -> Int4,
        unacknowledged -> Int4,
        deliveries_failed -> Int4,
        ok -> Bool,
        error -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    alert_acknowledgements (audit_log_id) {
        audit_log_id -> Uuid,
        user_id -> Nullable<Uuid>,
        note -> Nullable<Text>,
        acknowledged_at -> Timestamptz,
    }
}

diesel::table! {
    webhook_class_subscriptions (id) {
        id -> Uuid,
        webhook_id -> Uuid,
        category -> Nullable<Text>,
        min_severity -> Text,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    user_merges (id) {
        id -> Uuid,
        survivor_id -> Nullable<Uuid>,
        absorbed_id -> Uuid,
        absorbed_username -> Text,
        absorbed_email -> Text,
        absorbed_snapshot -> Jsonb,
        moved -> Jsonb,
        warnings -> Jsonb,
        actor_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    user_stripe_customers (id) {
        id -> Uuid,
        user_id -> Uuid,
        customer_id -> Text,
        subscription_id -> Nullable<Text>,
        subscription_status -> Nullable<Text>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        link_source -> Text,
    }
}

diesel::table! {
    places (id) {
        id -> Uuid,
        parent_id -> Nullable<Uuid>,
        place_type -> Text,
        #[max_length = 120]
        name -> Varchar,
        description -> Nullable<Text>,
        #[max_length = 255]
        external_id -> Nullable<Varchar>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        is_special -> Bool,
    }
}

diesel::table! {
    doors (id) {
        id -> Uuid,
        #[max_length = 120]
        name -> Varchar,
        location -> Nullable<Text>,
        description -> Nullable<Text>,
        enabled -> Bool,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        place_id_from -> Nullable<Uuid>,
        place_id_to -> Nullable<Uuid>,
    }
}

diesel::table! {
    access_rules (id) {
        id -> Uuid,
        resource_id -> Uuid,
        kind -> Text,
        value -> Text,
        effect -> Text,
        created_at -> Timestamptz,
        schedule_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    schedules (id) {
        id -> Uuid,
        #[max_length = 120]
        name -> Varchar,
        description -> Nullable<Text>,
        intervals -> Jsonb,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        is_public -> Bool,
    }
}

diesel::table! {
    home_links (id) {
        id -> Uuid,
        #[max_length = 120]
        label -> Varchar,
        url -> Text,
        description -> Nullable<Text>,
        #[max_length = 120]
        icon -> Nullable<Varchar>,
        audience -> Text,
        sort_order -> Int4,
        enabled -> Bool,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        expires_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    door_access_events (id) {
        id -> Uuid,
        door_id -> Uuid,
        user_id -> Nullable<Uuid>,
        method -> Text,
        card_id_attempted -> Nullable<Text>,
        granted -> Bool,
        reason -> Nullable<Text>,
        ip_address -> Nullable<Text>,
        occurred_at -> Timestamptz,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    door_checkins (id) {
        id -> Uuid,
        door_id -> Uuid,
        user_id -> Uuid,
        door_access_event_id -> Nullable<Uuid>,
        ip_address -> Nullable<Text>,
        user_agent -> Nullable<Text>,
        occurred_at -> Timestamptz,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    user_mfa_totp (id) {
        id -> Uuid,
        user_id -> Uuid,
        secret_base32 -> Text,
        confirmed_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        last_used_step -> Nullable<Int8>,
        label -> Varchar,
    }
}

diesel::table! {
    user_mfa_webauthn (id) {
        id -> Uuid,
        user_id -> Uuid,
        credential_id -> Bytea,
        passkey -> Jsonb,
        #[max_length = 120]
        label -> Varchar,
        created_at -> Timestamptz,
        last_used_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    user_mfa_recovery_codes (id) {
        id -> Uuid,
        user_id -> Uuid,
        code_hash -> Text,
        used_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    profile_config_versions (id) {
        id -> Uuid,
        version -> BigInt,
        profile_fields -> Jsonb,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        profiles_enabled -> Nullable<Bool>,
    }
}

diesel::table! {
    password_reset_tokens (id) {
        id -> Uuid,
        user_id -> Uuid,
        token_hash -> Text,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    email_verification_tokens (id) {
        id -> Uuid,
        user_id -> Uuid,
        token_hash -> Text,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        user_email_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    user_emails (id) {
        id -> Uuid,
        user_id -> Uuid,
        email -> Varchar,
        is_primary -> Bool,
        verified_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    cmi5_courses (id) {
        id -> Uuid,
        course_iri -> Text,
        title -> Nullable<Text>,
        description -> Nullable<Text>,
        content_path -> Text,
        manifest_xml -> Text,
        imported_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        deleted_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    cmi5_blocks (id) {
        id -> Uuid,
        course_id -> Uuid,
        parent_block_id -> Nullable<Uuid>,
        block_iri -> Nullable<Text>,
        title -> Nullable<Text>,
        position -> Int4,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    cmi5_assignable_units (id) {
        id -> Uuid,
        course_id -> Uuid,
        block_id -> Nullable<Uuid>,
        au_iri -> Text,
        title -> Nullable<Text>,
        launch_url -> Text,
        launch_parameters -> Nullable<Text>,
        launch_method -> Nullable<Text>,
        move_on -> Text,
        mastery_score -> Nullable<Float8>,
        position -> Int4,
        training_step_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    cmi5_registrations (id) {
        id -> Uuid,
        user_id -> Uuid,
        au_id -> Uuid,
        actor_account_name -> Text,
        launch_mode -> Text,
        satisfied_at -> Nullable<Timestamptz>,
        completed_at -> Nullable<Timestamptz>,
        passed_at -> Nullable<Timestamptz>,
        failed_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    cmi5_launch_tokens (id) {
        id -> Uuid,
        registration_id -> Uuid,
        fetch_token_hash -> Text,
        session_token_hash -> Nullable<Text>,
        fetch_consumed_at -> Nullable<Timestamptz>,
        expires_at -> Timestamptz,
        session_expires_at -> Timestamptz,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    cmi5_statements (id) {
        id -> Uuid,
        registration_id -> Uuid,
        statement_id -> Uuid,
        verb_iri -> Text,
        stored -> Timestamptz,
        statement -> Jsonb,
        voided -> Bool,
    }
}

diesel::table! {
    cmi5_state_documents (id) {
        id -> Uuid,
        registration_id -> Uuid,
        activity_iri -> Text,
        agent_account_name -> Text,
        state_id -> Text,
        document -> Jsonb,
        etag -> Text,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

// ── RBAC (#65) ───────────────────────────────────────────────────────────────
diesel::table! {
    permissions (key) {
        key -> Text,
        description -> Text,
    }
}

diesel::table! {
    roles (id) {
        id -> Uuid,
        name -> Text,
        description -> Text,
        is_system -> Bool,
        level -> Int2,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        display_name -> Nullable<Text>,
        is_tier -> Bool,
    }
}

diesel::table! {
    role_permissions (role_id, permission_key) {
        role_id -> Uuid,
        permission_key -> Text,
    }
}

diesel::table! {
    role_inheritance (role_id, inherits_role_id) {
        role_id -> Uuid,
        inherits_role_id -> Uuid,
    }
}

diesel::table! {
    user_roles (user_id, role_id) {
        user_id -> Uuid,
        role_id -> Uuid,
        by_hand -> Bool,
        by_plan -> Bool,
    }
}

diesel::table! {
    device_bindings (id) {
        id -> Uuid,
        resource_id -> Uuid,
        device_id -> Uuid,
        role -> Text,
        name -> Text,
        params -> Jsonb,
        on_disconnect -> Text,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        start_stage -> Int4,
        start_delay_ms -> Int4,
        run_on_ms -> Int4,
        pulse_ms -> Int4,
        hold_open_access -> Bool,
    }
}

diesel::table! {
    tool_interlocks (id) {
        id -> Uuid,
        tool_id -> Uuid,
        kind -> Text,
        condition -> Text,
        source_module_id -> Nullable<Uuid>,
        debounce_ms -> Int4,
        latch -> Bool,
        reset -> Text,
        enforcement -> Text,
        enabled -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::joinable!(space_device_auth -> space_devices (device_id));
diesel::joinable!(space_device_auth_requests -> users (created_by));
diesel::joinable!(tool_events -> tools (tool_id));
diesel::joinable!(tool_training_types -> tools (tool_id));
diesel::joinable!(tool_training_types -> users (created_by));
diesel::joinable!(tools -> users (created_by));
diesel::joinable!(training_instructors -> training_steps (training_step_id));
diesel::joinable!(training_steps -> tools (tool_id));
diesel::joinable!(training_steps -> users (created_by));
diesel::joinable!(user_tool_training -> tool_training_types (training_type_id));
diesel::joinable!(user_training_progress -> training_steps (training_step_id));
diesel::joinable!(webhook_auth_headers -> users (created_by));
diesel::joinable!(webhooks -> users (created_by));
diesel::joinable!(webhook_event_subscriptions -> webhooks (webhook_id));
diesel::joinable!(webhook_auth_links -> webhooks (webhook_id));
diesel::joinable!(webhook_auth_links -> webhook_auth_headers (auth_header_id));
diesel::joinable!(webhook_deliveries -> webhooks (webhook_id));
diesel::joinable!(webhook_deliveries -> audit_logs (audit_log_id));
diesel::joinable!(user_mfa_totp -> users (user_id));
diesel::joinable!(user_mfa_webauthn -> users (user_id));
diesel::joinable!(user_mfa_recovery_codes -> users (user_id));
diesel::joinable!(doors -> users (created_by));
// (places → places self-join not registered via `joinable!`; walked manually
// in the ancestor query helper.)
diesel::joinable!(tools -> places (place_id));
diesel::joinable!(space_devices -> places (place_id));
diesel::joinable!(access_rules -> schedules (schedule_id));
diesel::joinable!(schedules -> users (created_by));
diesel::joinable!(tools -> schedules (schedule_id));
diesel::joinable!(tools -> resources (id));
diesel::joinable!(oauth_authorization_requests -> oauth_clients (client_id));
diesel::joinable!(oauth_authorization_codes -> oauth_clients (client_id));
diesel::joinable!(card_sign_ins -> oauth_clients (client_id));
diesel::joinable!(card_sign_ins -> resources (resource_id));
diesel::joinable!(oauth_refresh_tokens -> oauth_clients (client_id));
diesel::joinable!(oauth_consents -> oauth_clients (client_id));
diesel::joinable!(notification_kinds -> oauth_clients (client_id));
diesel::joinable!(notification_preferences -> oauth_clients (client_id));
diesel::joinable!(notification_messages -> oauth_clients (client_id));
diesel::joinable!(doors -> resources (id));
diesel::joinable!(resource_sessions -> resources (resource_id));
diesel::joinable!(home_links -> users (created_by));
diesel::joinable!(visitor_document_versions -> visitor_documents (document_id));
diesel::joinable!(training_step_documents -> training_steps (training_step_id));
diesel::joinable!(training_step_documents -> visitor_documents (document_id));
diesel::joinable!(member_signatures -> visitor_document_versions (version_id));
diesel::joinable!(visits -> visitor_kiosks (kiosk_id));
diesel::joinable!(visit_agreements -> visits (visit_id));
diesel::joinable!(visit_agreements -> visitor_document_versions (version_id));
diesel::joinable!(visit_media -> visits (visit_id));
diesel::joinable!(visit_claims -> visits (visit_id));
diesel::joinable!(access_rules -> resources (resource_id));
diesel::joinable!(door_access_events -> doors (door_id));
diesel::joinable!(door_access_events -> users (user_id));
diesel::joinable!(door_checkins -> doors (door_id));
diesel::joinable!(door_checkins -> users (user_id));
diesel::joinable!(door_checkins -> door_access_events (door_access_event_id));
diesel::joinable!(profile_config_versions -> users (created_by));
diesel::joinable!(password_reset_tokens -> users (user_id));
diesel::joinable!(email_verification_tokens -> users (user_id));
diesel::joinable!(email_verification_tokens -> user_emails (user_email_id));
diesel::joinable!(user_emails -> users (user_id));
diesel::joinable!(user_stripe_customers -> users (user_id));
diesel::joinable!(user_merges -> users (survivor_id));
diesel::joinable!(alert_acknowledgements -> audit_logs (audit_log_id));
diesel::joinable!(alert_acknowledgements -> users (user_id));
diesel::joinable!(webhook_class_subscriptions -> webhooks (webhook_id));

diesel::joinable!(cmi5_courses -> users (imported_by));
diesel::joinable!(cmi5_blocks -> cmi5_courses (course_id));
diesel::joinable!(cmi5_assignable_units -> cmi5_courses (course_id));
diesel::joinable!(cmi5_assignable_units -> cmi5_blocks (block_id));
diesel::joinable!(cmi5_assignable_units -> training_steps (training_step_id));
diesel::joinable!(cmi5_registrations -> users (user_id));
diesel::joinable!(cmi5_registrations -> cmi5_assignable_units (au_id));
diesel::joinable!(cmi5_launch_tokens -> cmi5_registrations (registration_id));
diesel::joinable!(cmi5_statements -> cmi5_registrations (registration_id));
diesel::joinable!(cmi5_state_documents -> cmi5_registrations (registration_id));
diesel::joinable!(user_cards -> users (user_id));
// training_waivers has two FKs to users (user_id, waived_by), so a joinable! to
// users would be ambiguous; only the tools association is registered.
diesel::joinable!(training_waivers -> tools (tool_id));
// cmi5_blocks -> cmi5_blocks (parent_block_id) is a self-join; like the places
// self-reference, it is walked manually rather than registered via joinable!.
diesel::joinable!(power_outlets -> power_circuits (circuit_id));
diesel::joinable!(power_outlets -> places (place_id));
diesel::joinable!(power_receptacles -> power_outlets (outlet_id));
diesel::joinable!(tools -> power_receptacles (receptacle_id));
diesel::joinable!(device_bindings -> resources (resource_id));
diesel::joinable!(device_bindings -> space_devices (device_id));
diesel::joinable!(tool_interlocks -> tools (tool_id));
diesel::joinable!(tool_interlocks -> device_bindings (source_module_id));
diesel::joinable!(tool_power_state -> tools (tool_id));
diesel::joinable!(tool_rate_tiers -> tools (tool_id));
diesel::joinable!(tool_tier_assignments -> tools (tool_id));
diesel::joinable!(tool_tier_assignments -> tool_rate_tiers (tier_id));
diesel::joinable!(tool_usage_sessions -> tool_rate_tiers (tier_id));
// power_circuits -> power_circuits (parent_circuit_id) is a self-join; walked
// manually in the ancestor helper, like places and cmi5_blocks.

diesel::table! {
    oauth_clients (id) {
        id -> Uuid,
        client_id -> Text,
        name -> Text,
        secret_hash -> Nullable<Text>,
        confidential -> Bool,
        redirect_uris -> Array<Text>,
        post_logout_redirect_uris -> Array<Text>,
        allowed_scopes -> Array<Text>,
        skip_consent -> Bool,
        disabled -> Bool,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    oauth_signing_keys (kid) {
        kid -> Text,
        private_key_sealed -> Text,
        public_jwk -> Jsonb,
        created_at -> Timestamptz,
        retired_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    oauth_authorization_requests (id) {
        id -> Uuid,
        client_id -> Uuid,
        redirect_uri -> Text,
        scope -> Text,
        state -> Nullable<Text>,
        nonce -> Nullable<Text>,
        code_challenge -> Text,
        prompt -> Nullable<Text>,
        created_at -> Timestamptz,
        expires_at -> Timestamptz,
    }
}

diesel::table! {
    card_sign_ins (id) {
        id -> Uuid,
        resource_id -> Uuid,
        client_id -> Uuid,
        user_id -> Uuid,
        ticket_hash -> Nullable<Text>,
        code_hash -> Nullable<Text>,
        amr -> Text,
        tries -> Int4,
        created_at -> Timestamptz,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    oauth_authorization_codes (code_hash) {
        code_hash -> Text,
        client_id -> Uuid,
        user_id -> Uuid,
        redirect_uri -> Text,
        scope -> Text,
        nonce -> Nullable<Text>,
        code_challenge -> Text,
        auth_time -> Timestamptz,
        created_at -> Timestamptz,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    oauth_refresh_tokens (id) {
        id -> Uuid,
        token_hash -> Text,
        client_id -> Uuid,
        user_id -> Uuid,
        scope -> Text,
        auth_time -> Timestamptz,
        code_hash -> Nullable<Text>,
        created_at -> Timestamptz,
        expires_at -> Timestamptz,
        revoked_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    notification_kinds (client_id, kind) {
        client_id -> Uuid,
        kind -> Text,
        label -> Text,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    notification_preferences (user_id, client_id, kind) {
        user_id -> Uuid,
        client_id -> Uuid,
        kind -> Text,
        email -> Bool,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    notification_messages (id) {
        id -> Uuid,
        client_id -> Uuid,
        user_id -> Uuid,
        kind -> Text,
        urgency -> Text,
        dedupe_key -> Nullable<Text>,
        outcome -> Text,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    visitor_documents (id) {
        id -> Uuid,
        slug -> Text,
        position -> Int4,
        agreement_days -> Nullable<Int4>,
        retired_at -> Nullable<Timestamptz>,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        audience -> Text,
        members_sign_again -> Bool,
    }
}

diesel::table! {
    visitor_document_versions (id) {
        id -> Uuid,
        document_id -> Uuid,
        version -> Int8,
        title -> Text,
        kind -> Text,
        body_markdown -> Text,
        body_html -> Text,
        sha256 -> Text,
        created_by -> Nullable<Uuid>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    visitor_kiosks (id) {
        id -> Uuid,
        name -> Text,
        place_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        take_photo -> Bool,
        host_tap -> Text,
    }
}

diesel::table! {
    visit_claims (token_hash) {
        token_hash -> Text,
        visit_id -> Uuid,
        expires_at -> Timestamptz,
        used_at -> Nullable<Timestamptz>,
        user_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    passes (id) {
        id -> Uuid,
        user_id -> Uuid,
        token_hash -> Text,
        issued_at -> Timestamptz,
        revoked_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    kiosk_card_registrations (kiosk_id) {
        kiosk_id -> Uuid,
        user_id -> Uuid,
        expires_at -> Timestamptz,
        outcome -> Nullable<Text>,
    }
}

diesel::table! {
    kiosk_taps (id) {
        id -> Uuid,
        kiosk_id -> Uuid,
        user_id -> Nullable<Uuid>,
        created_at -> Timestamptz,
        taken_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    visits (id) {
        id -> Uuid,
        kiosk_id -> Uuid,
        place_id -> Nullable<Uuid>,
        visitor_name -> Text,
        email -> Nullable<Text>,
        phone -> Nullable<Text>,
        minor -> Bool,
        guardian_name -> Nullable<Text>,
        client_time -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
        photo_status -> Nullable<Text>,
        held_at -> Nullable<Timestamptz>,
        held_by -> Nullable<Uuid>,
        hold_reason -> Nullable<Text>,
        media_removed_at -> Nullable<Timestamptz>,
        user_id -> Nullable<Uuid>,
        host_user_id -> Nullable<Uuid>,
    }
}

diesel::table! {
    visit_tombstones (visit_id) {
        visit_id -> Uuid,
        kiosk_id -> Nullable<Uuid>,
        visited_at -> Timestamptz,
        removed_at -> Timestamptz,
        reason -> Text,
    }
}

diesel::table! {
    visit_agreements (visit_id, document_id) {
        visit_id -> Uuid,
        document_id -> Uuid,
        version_id -> Uuid,
        sha256 -> Text,
        answer -> Text,
        carried_from -> Nullable<Uuid>,
    }
}

diesel::table! {
    visit_media (visit_id, kind) {
        visit_id -> Uuid,
        kind -> Text,
        sealed -> Bytea,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    oauth_consents (user_id, client_id) {
        user_id -> Uuid,
        client_id -> Uuid,
        scopes -> Array<Text>,
        granted_at -> Timestamptz,
    }
}

diesel::allow_tables_to_appear_in_same_query!(
    member_signatures,
    onboarding_grace,
    onboarding_reminders,
    training_step_documents,
    alert_acknowledgements,
    alert_heartbeat_runs,
    audit_event_types,
    audit_logs,
    groupsio_sync_runs,
    membership_automation_rules,
    membership_dues_overrides,
    membership_ledger,
    membership_plan_prices,
    membership_plan_roles,
    membership_plans,
    membership_role_proposals,
    membership_sync_runs,
    space_device_auth,
    space_device_auth_requests,
    space_devices,
    tool_events,
    tool_training_types,
    tool_usage_sessions,
    tools,
    training_instructors,
    training_prerequisites,
    training_steps,
    training_waivers,
    doors,
    door_access_events,
    access_rules,
    door_checkins,
    places,
    schedules,
    home_links,
    user_mfa_recovery_codes,
    user_mfa_totp,
    user_cards,
    user_mfa_webauthn,
    user_emails,
    user_merges,
    webhook_class_subscriptions,
    user_stripe_customers,
    user_tool_training,
    user_training_progress,
    users,
    webhook_auth_headers,
    webhooks,
    webhook_event_subscriptions,
    webhook_auth_links,
    webhook_deliveries,
    profile_config_versions,
    password_reset_tokens,
    email_verification_tokens,
    cmi5_courses,
    cmi5_blocks,
    cmi5_assignable_units,
    cmi5_registrations,
    cmi5_launch_tokens,
    cmi5_statements,
    cmi5_state_documents,
    power_circuits,
    power_outlets,
    power_receptacles,
    tool_power_state,
    tool_rate_tiers,
    tool_tier_assignments,
    device_bindings,
    tool_interlocks,
    resources,
    oauth_clients,
    oauth_signing_keys,
    oauth_authorization_requests,
    card_sign_ins,
    oauth_authorization_codes,
    oauth_refresh_tokens,
    oauth_consents,
    notification_kinds,
    notification_preferences,
    notification_messages,
    visitor_documents,
    visitor_document_versions,
    visitor_kiosks,
    visits,
    visit_agreements,
    visit_media,
    visit_tombstones,
    kiosk_taps,
    visit_claims,
    passes,
    kiosk_card_registrations,
);
