//! Backoffice API tokens, compatible with Laravel Sanctum.
//!
//! Sanctum stores `sha256(plain)` in `personal_access_tokens.token` and gives
//! the client `{id}|{plain}`. Both formats are reproduced here, so a token
//! issued by the PHP app keeps working after the cutover, and a token issued
//! here works in the PHP app while both run side by side.

use laravel::prelude::*;
use laravel::time::ToSpan;
use sha2::{Digest, Sha256};

use crate::models::{PersonalAccessToken, User};

/// The `tokenable_type` Sanctum writes for the PHP `User` model.
pub const USER_TOKENABLE_TYPE: &str = "App\\Model\\Entity\\User";

/// Name of the backoffice token, as the PHP app creates it.
pub const BACKOFFICE_TOKEN_NAME: &str = "backoffice";

pub struct TokenService;

impl TokenService {
    /// Hash a plain-text token the way Sanctum stores it.
    pub fn hash(plain: &str) -> String {
        let digest = Sha256::digest(plain.as_bytes());

        hex::encode(digest)
    }

    /// Issue a backoffice token for `user`, revoking any previous one.
    ///
    /// Only one backoffice session is active per user, as in the PHP app: a
    /// re-login invalidates the old token so a leaked token cannot outlive it.
    pub async fn issue_backoffice_token(
        user: &User,
        ttl_minutes: u64,
    ) -> laravel::Result<(String, laravel::time::Timestamp)> {
        PersonalAccessToken::query()
            .filter(PersonalAccessToken::tokenable_type.eq(USER_TOKENABLE_TYPE))
            .filter(PersonalAccessToken::tokenable_id.eq(user.id))
            .filter(PersonalAccessToken::name.eq(BACKOFFICE_TOKEN_NAME))
            .delete()
            .await?;

        let plain = crate::support::FormatHelper::random_string(40);
        let expires_at: laravel::time::Timestamp = (laravel::now() + (ttl_minutes.max(1) as i64).minutes()).into();

        let token = laravel::model::create!(PersonalAccessToken {
            tokenable_type: String::from(USER_TOKENABLE_TYPE),
            tokenable_id: user.id,
            name: String::from(BACKOFFICE_TOKEN_NAME),
            token: Self::hash(&plain),
            abilities: Some(String::from("[\"*\"]")),
            expires_at: Some(expires_at),
        })
        .await?;

        Ok((format!("{}|{plain}", token.id), expires_at))
    }

    /// Find the token row behind a client's `{id}|{plain}`, when it is valid.
    ///
    /// Mirrors `PersonalAccessToken::findToken`: a bare token is matched by
    /// its hash, a `{id}|{plain}` token by id and constant-time hash compare.
    pub async fn find_valid(plain_token: &str) -> laravel::Result<Option<PersonalAccessToken>> {
        let Some(token) = Self::find(plain_token).await? else {
            return Ok(None);
        };

        if token.expires_at.is_some_and(|expires_at| expires_at.is_past()) {
            return Ok(None);
        }

        Ok(Some(token))
    }

    /// Find the token row without checking expiration.
    pub async fn find(plain_token: &str) -> laravel::Result<Option<PersonalAccessToken>> {
        match plain_token.split_once('|') {
            Some((id, plain)) => {
                let Ok(id) = id.parse::<i64>() else {
                    return Ok(None);
                };

                let Some(token) = PersonalAccessToken::find(id).await? else {
                    return Ok(None);
                };

                let expected = token.token.as_bytes();
                let actual = Self::hash(plain);
                let matches = subtle::ConstantTimeEq::ct_eq(expected, actual.as_bytes()).into();

                Ok(if matches { Some(token) } else { None })
            }
            None => PersonalAccessToken::first_where(PersonalAccessToken::token.eq(Self::hash(plain_token))).await,
        }
    }

    /// Record that the token was just used, as Sanctum does on each request.
    pub async fn touch(token: &PersonalAccessToken) -> laravel::Result<()> {
        let now = laravel::now();

        let mut token = token.clone();
        laravel::model::update!(token { last_used_at: Some(now) }).await?;

        Ok(())
    }

    /// Revoke the token of the current session.
    pub async fn revoke(plain_token: &str) -> laravel::Result<()> {
        if let Some(token) = Self::find(plain_token).await? {
            token.delete().await?;
        }

        Ok(())
    }
}
