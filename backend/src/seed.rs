use sqlx::PgPool;
use uuid::Uuid;
use tracing::info;

use crate::error::AppResult;

/// Run seeder if database is empty. Uses advisory lock to prevent races.
pub async fn run_seeder(pool: &PgPool) -> AppResult<()> {
    let mut tx = pool.begin().await?;

    // Acquire advisory lock to prevent concurrent seeding
    sqlx::query("SELECT pg_advisory_xact_lock(1)")
        .execute(&mut *tx)
        .await?;

    // Check if item_types is empty
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_types")
        .fetch_one(&mut *tx)
        .await?;

    if count > 0 {
        info!("Database already seeded, skipping");
        tx.commit().await?;
        return Ok(());
    }

    info!("Seeding database with demo data...");

    let now = chrono::Utc::now();

    // =========================================================================
    // Table 1: Design Zones
    // =========================================================================
    let design_zones_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO item_types (id, name, slug, code_prefix, description, icon, label_field_key, next_item_number, created_at)
           VALUES ($1, 'Design Zones', 'design-zones', 'ZONE', 'Ship compartment and zone definitions', 'layers', 'zone_name', 4, $2)"#,
    )
    .bind(design_zones_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // Design Zones fields
    let field_zone_name_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Zone Name', 'zone_name', 'text', '{}', true, 0)"#,
    )
    .bind(field_zone_name_id)
    .bind(design_zones_id)
    .execute(&mut *tx)
    .await?;

    let field_deck_level_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Deck Level', 'deck_level', 'enum', $3, false, 1)"#,
    )
    .bind(field_deck_level_id)
    .bind(design_zones_id)
    .bind(serde_json::json!({ "options": ["01 Deck", "Main Deck", "2nd Deck", "Tank Top"] }))
    .execute(&mut *tx)
    .await?;

    let field_fire_rating_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Fire Rating', 'fire_rating', 'enum', $3, false, 2)"#,
    )
    .bind(field_fire_rating_id)
    .bind(design_zones_id)
    .bind(serde_json::json!({ "options": ["A-60", "A-30", "B-15"] }))
    .execute(&mut *tx)
    .await?;

    let field_max_weight_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Max Weight Budget', 'max_weight_budget', 'unit_number', $3, false, 3)"#,
    )
    .bind(field_max_weight_id)
    .bind(design_zones_id)
    .bind(serde_json::json!({ "unit": "tonnes" }))
    .execute(&mut *tx)
    .await?;

    // Design Zone Items
    // ZONE-001: Aft Engine Room
    let zone_001_id = Uuid::now_v7();
    let zone_001_props = serde_json::json!({
        "zone_name": "Aft Engine Room",
        "deck_level": "Tank Top",
        "fire_rating": "A-60",
        "max_weight_budget": { "value": 450.0, "unit": "tonnes" }
    });
    let zone_001_search = "zone-001 1.a aft engine room tank top a-60 450 tonnes".to_string();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, 'ZONE-001', '1.A', true, $3, $4, 'engineer', $5, $5)"#,
    )
    .bind(zone_001_id)
    .bind(design_zones_id)
    .bind(&zone_001_props)
    .bind(&zone_001_search)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(zone_001_id)
    .bind(&zone_001_props)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // ZONE-002: Combat Information Center
    let zone_002_id = Uuid::now_v7();
    let zone_002_props = serde_json::json!({
        "zone_name": "Combat Information Center",
        "deck_level": "01 Deck",
        "fire_rating": "A-60",
        "max_weight_budget": { "value": 85.0, "unit": "tonnes" }
    });
    let zone_002_search = "zone-002 1.a combat information center 01 deck a-60 85 tonnes".to_string();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, 'ZONE-002', '1.A', true, $3, $4, 'engineer', $5, $5)"#,
    )
    .bind(zone_002_id)
    .bind(design_zones_id)
    .bind(&zone_002_props)
    .bind(&zone_002_search)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(zone_002_id)
    .bind(&zone_002_props)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // ZONE-003: Forward Magazine
    let zone_003_id = Uuid::now_v7();
    let zone_003_props = serde_json::json!({
        "zone_name": "Forward Magazine",
        "deck_level": "2nd Deck",
        "fire_rating": "A-60",
        "max_weight_budget": { "value": 210.0, "unit": "tonnes" }
    });
    let zone_003_search = "zone-003 1.a forward magazine 2nd deck a-60 210 tonnes".to_string();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, 'ZONE-003', '1.A', true, $3, $4, 'engineer', $5, $5)"#,
    )
    .bind(zone_003_id)
    .bind(design_zones_id)
    .bind(&zone_003_props)
    .bind(&zone_003_search)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(zone_003_id)
    .bind(&zone_003_props)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // =========================================================================
    // Table 2: Hazard Register
    // =========================================================================
    let hazard_register_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO item_types (id, name, slug, code_prefix, description, icon, label_field_key, next_item_number, created_at)
           VALUES ($1, 'Hazard Register', 'hazard-register', 'HAZ', 'Safety hazard tracking and mitigation', 'shield-alert', 'hazard_title', 5, $2)"#,
    )
    .bind(hazard_register_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // Hazard Register fields
    let field_hazard_title_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Hazard Title', 'hazard_title', 'text', '{}', true, 0)"#,
    )
    .bind(field_hazard_title_id)
    .bind(hazard_register_id)
    .execute(&mut *tx)
    .await?;

    let field_severity_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Severity', 'severity', 'enum', $3, false, 1)"#,
    )
    .bind(field_severity_id)
    .bind(hazard_register_id)
    .bind(serde_json::json!({ "options": ["Catastrophic", "Critical", "Marginal"] }))
    .execute(&mut *tx)
    .await?;

    let field_design_zone_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Design Zones', 'design_zones', 'record_link', $3, false, 2)"#,
    )
    .bind(field_design_zone_id)
    .bind(hazard_register_id)
    .bind(serde_json::json!({
        "target_item_type_id": design_zones_id.to_string(),
        "display_field_key": "zone_name"
    }))
    .execute(&mut *tx)
    .await?;

    let field_mitigation_status_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO field_definitions (id, item_type_id, name, key, data_type, config, is_required, display_order)
           VALUES ($1, $2, 'Mitigation Status', 'mitigation_status', 'enum', $3, false, 3)"#,
    )
    .bind(field_mitigation_status_id)
    .bind(hazard_register_id)
    .bind(serde_json::json!({ "options": ["Open", "In Progress", "Mitigated"] }))
    .execute(&mut *tx)
    .await?;

    // HAZ-001: Fuel oil spray fire (linked to ZONE-001)
    let haz_001_id = Uuid::now_v7();
    let haz_001_props = serde_json::json!({
        "hazard_title": "Fuel oil spray fire",
        "severity": "Catastrophic",
        "mitigation_status": "In Progress"
    });
    let haz_001_search = "haz-001 1.a fuel oil spray fire catastrophic in progress".to_string();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, 'HAZ-001', '1.A', true, $3, $4, 'engineer', $5, $5)"#,
    )
    .bind(haz_001_id)
    .bind(hazard_register_id)
    .bind(&haz_001_props)
    .bind(&haz_001_search)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // Link HAZ-001 to ZONE-001
    let link_001_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id, created_at)
           VALUES ($1, $2, 'design_zones', $3, $4)"#,
    )
    .bind(link_001_id)
    .bind(haz_001_id)
    .bind(zone_001_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_001_id)
    .bind(&haz_001_props)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'ADD_LINK', 'design_zones', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_001_id)
    .bind(serde_json::json!(zone_001_id.to_string()))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // HAZ-002: Magazine thermal runaway (linked to ZONE-001)
    let haz_002_id = Uuid::now_v7();
    let haz_002_props = serde_json::json!({
        "hazard_title": "Magazine thermal runaway",
        "severity": "Catastrophic",
        "mitigation_status": "Open"
    });
    let haz_002_search = "haz-002 1.a magazine thermal runaway catastrophic open".to_string();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, 'HAZ-002', '1.A', true, $3, $4, 'engineer', $5, $5)"#,
    )
    .bind(haz_002_id)
    .bind(hazard_register_id)
    .bind(&haz_002_props)
    .bind(&haz_002_search)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let link_002_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id, created_at)
           VALUES ($1, $2, 'design_zones', $3, $4)"#,
    )
    .bind(link_002_id)
    .bind(haz_002_id)
    .bind(zone_001_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_002_id)
    .bind(&haz_002_props)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'ADD_LINK', 'design_zones', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_002_id)
    .bind(serde_json::json!(zone_001_id.to_string()))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // HAZ-003: CIC cable-tray fire (linked to ZONE-002)
    let haz_003_id = Uuid::now_v7();
    let haz_003_props = serde_json::json!({
        "hazard_title": "CIC cable-tray fire",
        "severity": "Critical",
        "mitigation_status": "Mitigated"
    });
    let haz_003_search = "haz-003 1.a cic cable-tray fire critical mitigated".to_string();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, 'HAZ-003', '1.A', true, $3, $4, 'engineer', $5, $5)"#,
    )
    .bind(haz_003_id)
    .bind(hazard_register_id)
    .bind(&haz_003_props)
    .bind(&haz_003_search)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let link_003_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id, created_at)
           VALUES ($1, $2, 'design_zones', $3, $4)"#,
    )
    .bind(link_003_id)
    .bind(haz_003_id)
    .bind(zone_002_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_003_id)
    .bind(&haz_003_props)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'ADD_LINK', 'design_zones', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_003_id)
    .bind(serde_json::json!(zone_002_id.to_string()))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // HAZ-004: Lube-oil flooding (linked to ZONE-003)
    let haz_004_id = Uuid::now_v7();
    let haz_004_props = serde_json::json!({
        "hazard_title": "Lube-oil flooding",
        "severity": "Marginal",
        "mitigation_status": "Mitigated"
    });
    let haz_004_search = "haz-004 1.a lube-oil flooding marginal mitigated".to_string();

    sqlx::query(
        r#"INSERT INTO items (id, item_type_id, item_code, revision, is_latest,
                              properties, search_text, created_by, created_at, updated_at)
           VALUES ($1, $2, 'HAZ-004', '1.A', true, $3, $4, 'engineer', $5, $5)"#,
    )
    .bind(haz_004_id)
    .bind(hazard_register_id)
    .bind(&haz_004_props)
    .bind(&haz_004_search)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let link_004_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO item_links (id, source_item_id, source_field_key, target_item_id, created_at)
           VALUES ($1, $2, 'design_zones', $3, $4)"#,
    )
    .bind(link_004_id)
    .bind(haz_004_id)
    .bind(zone_003_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'CREATE', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_004_id)
    .bind(&haz_004_props)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let audit_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO audit_logs (id, item_id, action, field_key, new_value, changed_by, changed_at)
           VALUES ($1, $2, 'ADD_LINK', 'design_zones', $3, 'engineer', $4)"#,
    )
    .bind(audit_id)
    .bind(haz_004_id)
    .bind(serde_json::json!(zone_003_id.to_string()))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    info!("Database seeding complete!");
    Ok(())
}
