//! The task's Ticket tab (TKT-25, TKT-26): one Jira ticket read whole, and
//! what can be done to it from there. Moves go through `jira_transitions` /
//! `jira_transition`, as the Tickets view's do.

use tauri::State;

use crate::error::{Error, Result};
use crate::integrations::jira::detail::{Person, TicketDetail};

use super::jira::jira_client;
use super::AppState;

#[tauri::command]
pub async fn jira_ticket(state: State<'_, AppState>, key: String) -> Result<TicketDetail> {
    let (client, _) = jira_client(&state)?;
    client.detail(&key).await
}

#[tauri::command]
pub async fn jira_assignable(state: State<'_, AppState>, key: String, query: String) -> Result<Vec<Person>> {
    let (client, _) = jira_client(&state)?;
    client.assignable(&key, &query).await
}

/// `account_id` None leaves the ticket with nobody.
#[tauri::command]
pub async fn jira_assign(state: State<'_, AppState>, key: String, account_id: Option<String>) -> Result<()> {
    let (client, _) = jira_client(&state)?;
    client.set_assignee(&key, account_id.as_deref()).await
}

#[tauri::command]
pub async fn jira_comment(state: State<'_, AppState>, key: String, text: String) -> Result<()> {
    if text.trim().is_empty() {
        return Err(Error::Other("Write something to comment first.".into()));
    }
    let (client, _) = jira_client(&state)?;
    client.comment(&key, text.trim_end()).await
}
