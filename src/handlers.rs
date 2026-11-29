use crate::db::CartStore;
use crate::error::{AppError, AppResult};
use crate::models::{CartResponse, HealthCheck, HealthResponse, Item, ItemRequest};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;
use serde::Deserialize;

#[derive(Clone)]
pub struct AppState {
    pub store: CartStore,
}

pub async fn get_cart(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
) -> AppResult<Json<CartResponse>> {
    let cart = state.store.get_or_create(&customer_id).await?;
    Ok(Json(cart.into()))
}

pub async fn delete_cart(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
) -> impl IntoResponse {
    match state.store.delete(&customer_id).await {
        Ok(()) => StatusCode::ACCEPTED,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[derive(Debug, Deserialize)]
pub struct MergeQuery {
    #[serde(rename = "sessionId")]
    pub session_id: String,
}

pub async fn merge_carts(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    Query(query): Query<MergeQuery>,
) -> impl IntoResponse {
    match state.store.merge(&customer_id, &query.session_id).await {
        Ok(()) => StatusCode::ACCEPTED,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub async fn get_items(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
) -> AppResult<Json<Vec<Item>>> {
    let cart = state.store.get_or_create(&customer_id).await?;
    Ok(Json(cart.items))
}

pub async fn get_item(
    State(state): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
) -> AppResult<Json<Item>> {
    let cart = state.store.get_or_create(&customer_id).await?;
    cart.find_item(&item_id)
        .cloned()
        .map(Json)
        .ok_or_else(|| AppError::Internal("Cannot find item in cart".into()))
}

pub async fn add_item(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    Json(body): Json<ItemRequest>,
) -> AppResult<(StatusCode, Json<Item>)> {
    let item = Item::new(body.item_id, body.quantity, body.unit_price);
    let saved = state.store.add_item(&customer_id, item).await?;
    Ok((StatusCode::CREATED, Json(saved)))
}

pub async fn update_item(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    Json(body): Json<ItemRequest>,
) -> impl IntoResponse {
    match state
        .store
        .update_item(
            &customer_id,
            &body.item_id,
            body.quantity,
            Some(body.unit_price),
        )
        .await
    {
        Ok(()) => StatusCode::ACCEPTED,
        Err(AppError::Internal(_)) => StatusCode::INTERNAL_SERVER_ERROR,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub async fn delete_item(
    State(state): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
) -> impl IntoResponse {
    match state.store.remove_item(&customer_id, &item_id).await {
        Ok(()) => StatusCode::ACCEPTED,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let now = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    let db_ok = state.store.ping().await;
    Json(HealthResponse {
        health: vec![
            HealthCheck {
                service: "carts".into(),
                status: "OK".into(),
                date: now.clone(),
            },
            HealthCheck {
                service: "carts-db".into(),
                status: if db_ok { "OK".into() } else { "err".into() },
                date: now,
            },
        ],
    })
}
