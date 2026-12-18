use crate::error::AppResult;
use crate::models::{SettingsPayload, SettingsUpdatePayload};
use crate::routes::AppState;
use axum::extract::State;
use axum::Json;

pub async fn get_settings(State(state): State<AppState>) -> AppResult<Json<SettingsPayload>> {
    let payload = state
        .db
        .get_settings_payload(&state.config, &state.cipher)
        .await?;
    Ok(Json(payload))
}

pub async fn update_settings(
    State(state): State<AppState>,
    Json(payload): Json<SettingsUpdatePayload>,
) -> AppResult<Json<SettingsPayload>> {
    let updated = state
        .db
        .update_settings(payload, &state.config, &state.cipher)
        .await?;
    Ok(Json(updated))
}
