//! The owner account: created once from the command line, handed over but
//! never removed.

use std::io::{BufRead, IsTerminal};

use leafshutter_core::accounts::{check_display_name, check_email, check_username};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::password::{self, Passwords};
use crate::config;

pub async fn owner_exists(db: &PgPool) -> sqlx::Result<bool> {
    sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM users WHERE role = 'owner') AS "exists!""#)
        .fetch_one(db)
        .await
}

pub struct NewOwner {
    pub display_name: String,
    pub username: String,
    pub email: String,
    pub password: String,
}

#[derive(Debug, thiserror::Error)]
pub enum OwnerError {
    #[error(
        "this instance already has an owner; the role can only be handed over in the admin area"
    )]
    AlreadyExists,
    #[error("{field}: {message}")]
    Invalid {
        field: &'static str,
        message: String,
    },
    #[error("{0}")]
    Taken(&'static str),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

fn invalid(field: &'static str) -> impl Fn(String) -> OwnerError {
    move |message| OwnerError::Invalid { field, message }
}

/// Creates the owner account. Fails when an owner exists already.
pub async fn create(
    db: &PgPool,
    passwords: &Passwords,
    owner: &NewOwner,
) -> Result<Uuid, OwnerError> {
    check_display_name(&owner.display_name).map_err(invalid("name"))?;
    check_username(&owner.username).map_err(invalid("username"))?;
    check_email(&owner.email).map_err(invalid("email"))?;
    password::check_new(&owner.password).map_err(invalid("password"))?;
    if owner_exists(db).await? {
        return Err(OwnerError::AlreadyExists);
    }

    let hash = passwords.hash(&owner.password).await?;
    let id = crate::db::new_id();
    let result = sqlx::query!(
        "INSERT INTO users (id, username, display_name, email, password_hash, role)
         VALUES ($1, $2, $3, $4, $5, 'owner')",
        id,
        owner.username,
        owner.display_name.trim(),
        owner.email,
        hash,
    )
    .execute(db)
    .await;
    match result {
        Ok(_) => Ok(id),
        Err(sqlx::Error::Database(e)) => Err(match e.constraint() {
            // Another create-owner won the race.
            Some("users_single_owner") => OwnerError::AlreadyExists,
            Some("users_username_key") => OwnerError::Taken("this username is taken"),
            Some("users_email_key") => OwnerError::Taken("this email address is taken"),
            _ => OwnerError::Database(sqlx::Error::Database(e)),
        }),
        Err(e) => Err(e.into()),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HandOverError {
    #[error("there is no active admin with this username")]
    NoSuchAdmin,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Makes an active admin the owner; the previous owner becomes an admin.
pub async fn hand_over(db: &PgPool, from: Uuid, to_username: &str) -> Result<Uuid, HandOverError> {
    let mut tx = db.begin().await?;
    let to = sqlx::query_scalar!(
        "SELECT id FROM users
         WHERE lower(username) = lower($1) AND role = 'admin' AND NOT deactivated
         FOR UPDATE",
        to_username
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(HandOverError::NoSuchAdmin)?;
    sqlx::query!(
        "UPDATE users SET role = 'admin' WHERE id = $1 AND role = 'owner'",
        from
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("UPDATE users SET role = 'owner' WHERE id = $1", to)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(to)
}

/// A new password from standard input (`from_stdin`), or asked for twice in
/// the terminal.
fn read_new_password(from_stdin: bool, prompt: &str) -> anyhow::Result<String> {
    if from_stdin {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_owned());
    }
    anyhow::ensure!(
        std::io::stdin().is_terminal(),
        "no terminal for the password prompt; use --password-stdin"
    );
    Ok(dialoguer::Password::new()
        .with_prompt(format!(
            "{prompt} (at least {} characters)",
            password::MIN_LEN
        ))
        .with_confirmation("Repeat the password", "The passwords don't match")
        .validate_with(|v: &String| password::check_new(v))
        .interact()?)
}

/// `leafshutter create-owner`: asks for the missing details and creates the
/// owner account.
pub async fn run_command(args: &config::CreateOwner) -> anyhow::Result<()> {
    let db = crate::db::connect(&args.database.database_url).await?;
    if owner_exists(&db).await? {
        anyhow::bail!(OwnerError::AlreadyExists);
    }
    let passwords = args.argon2.passwords()?;

    let interactive = std::io::stdin().is_terminal();
    let ask = |prompt: &str,
               given: &Option<String>,
               check: fn(&str) -> Result<(), String>|
     -> anyhow::Result<String> {
        if let Some(value) = given {
            check(value).map_err(|m| anyhow::anyhow!("{prompt}: {m}"))?;
            return Ok(value.clone());
        }
        anyhow::ensure!(
            interactive,
            "{prompt} is missing; pass it as an option or run the command in a terminal"
        );
        Ok(dialoguer::Input::<String>::new()
            .with_prompt(prompt)
            .validate_with(|v: &String| check(v))
            .interact_text()?)
    };
    let display_name = ask("Name", &args.display_name, check_display_name)?;
    let username = ask("Username", &args.username, check_username)?;
    let email = ask("Email", &args.email, check_email)?;

    let password = read_new_password(args.password_stdin, "Password")?;

    let owner = NewOwner {
        display_name,
        username,
        email,
        password,
    };
    create(&db, &passwords, &owner).await?;
    println!(
        "Created the owner account {}. Sign in with this username or email address.",
        owner.username
    );
    db.close().await;
    Ok(())
}

/// Sets a new password for the account with this username or email address.
/// Every session and open reset link of the account ends;
/// `remove_second_factors` also removes its passkeys, authenticator app and
/// recovery codes. Returns the username.
pub async fn reset_password(
    db: &PgPool,
    passwords: &Passwords,
    login: &str,
    new_password: &str,
    remove_second_factors: bool,
) -> anyhow::Result<String> {
    password::check_new(new_password).map_err(|m| anyhow::anyhow!("password: {m}"))?;
    let login = login.trim().to_lowercase();
    let user = sqlx::query!(
        "SELECT id, username FROM users WHERE lower(username) = $1 OR lower(email) = $1",
        login
    )
    .fetch_optional(db)
    .await?
    .ok_or_else(|| anyhow::anyhow!("there is no account with the username or email {login}"))?;
    let hash = passwords.hash(new_password).await?;
    let mut tx = db.begin().await?;
    sqlx::query!(
        "UPDATE users SET password_hash = $2 WHERE id = $1",
        user.id,
        hash
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("DELETE FROM sessions WHERE user_id = $1", user.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "DELETE FROM password_resets WHERE user_id = $1 AND used_at IS NULL",
        user.id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("DELETE FROM pending_sign_ins WHERE user_id = $1", user.id)
        .execute(&mut *tx)
        .await?;
    let removed = if remove_second_factors {
        crate::second_factor::remove_all(&mut tx, user.id).await?
    } else {
        0
    };
    tx.commit().await?;
    tracing::info!(user = %user.id, second_factors_removed = removed, "password set from the command line");
    Ok(user.username)
}

/// `leafshutter reset-password <username>`: asks for a new password (or
/// reads it from standard input) and sets it.
pub async fn reset_password_command(args: &config::ResetPassword) -> anyhow::Result<()> {
    let db = crate::db::connect(&args.database.database_url).await?;
    let passwords = args.argon2.passwords()?;
    let new_password = read_new_password(args.password_stdin, "New password")?;
    let username = reset_password(
        &db,
        &passwords,
        &args.username,
        &new_password,
        args.remove_second_factors,
    )
    .await?;
    println!("Set a new password for {username}. Every session of the account has ended.");
    if args.remove_second_factors {
        println!("Removed the account's passkeys, authenticator app and recovery codes.");
    }
    db.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::password::for_tests;

    fn owner(username: &str) -> NewOwner {
        NewOwner {
            display_name: "Anna Schmidt".into(),
            username: username.into(),
            email: format!("{username}@example.test"),
            password: "a long enough password".into(),
        }
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn the_command_line_sets_a_new_password_and_ends_sessions(db: PgPool) {
        let passwords = for_tests();
        create(&db, &passwords, &owner("anna")).await.unwrap();
        let id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username = 'anna'")
            .fetch_one(&db)
            .await
            .unwrap();
        crate::auth::session::create(&db, id, None, 30)
            .await
            .unwrap();
        assert!(
            reset_password(&db, &passwords, "Anna@Example.test", "short", false)
                .await
                .is_err(),
            "too short"
        );
        assert!(
            reset_password(&db, &passwords, "nobody", "a new long password", false)
                .await
                .is_err()
        );
        let name = reset_password(
            &db,
            &passwords,
            "Anna@Example.test",
            "a new long password",
            false,
        )
        .await
        .unwrap();
        assert_eq!(name, "anna");
        let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(sessions, 0);
        let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(passwords.verify("a new long password", Some(&hash)).await);
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn the_first_owner_is_created_and_a_second_refused(db: PgPool) {
        assert!(!owner_exists(&db).await.unwrap());
        create(&db, &for_tests(), &owner("anna")).await.unwrap();
        assert!(owner_exists(&db).await.unwrap());
        let second = create(&db, &for_tests(), &owner("ben")).await.unwrap_err();
        assert!(matches!(second, OwnerError::AlreadyExists), "{second}");
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn invalid_details_are_rejected_by_field(db: PgPool) {
        let mut bad = owner("anna");
        bad.password = "short".into();
        let error = create(&db, &for_tests(), &bad).await.unwrap_err();
        assert!(error.to_string().starts_with("password: "), "{error}");
        let error = create(&db, &for_tests(), &owner("Anna")).await.unwrap_err();
        assert!(error.to_string().starts_with("username: "), "{error}");
        assert!(!owner_exists(&db).await.unwrap());
    }

    async fn add_user(db: &PgPool, username: &str, role: &str) -> Uuid {
        let id = crate::db::new_id();
        sqlx::query!(
            "INSERT INTO users (id, username, display_name, email, role) VALUES ($1, $2, $2, $2 || '@example.test', $3)",
            id,
            username,
            role
        )
        .execute(db)
        .await
        .unwrap();
        id
    }

    async fn role(db: &PgPool, id: Uuid) -> String {
        sqlx::query_scalar!("SELECT role FROM users WHERE id = $1", id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn the_role_can_be_handed_to_an_admin(db: PgPool) {
        let anna = create(&db, &for_tests(), &owner("anna")).await.unwrap();
        let ben = add_user(&db, "ben", "admin").await;
        let carla = add_user(&db, "carla", "editor").await;

        assert!(matches!(
            hand_over(&db, anna, "carla").await,
            Err(HandOverError::NoSuchAdmin)
        ));
        assert!(matches!(
            hand_over(&db, anna, "nobody").await,
            Err(HandOverError::NoSuchAdmin)
        ));
        hand_over(&db, anna, "ben").await.unwrap();
        assert_eq!(
            (
                role(&db, anna).await,
                role(&db, ben).await,
                role(&db, carla).await
            ),
            ("admin".into(), "owner".into(), "editor".into())
        );
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn the_owner_role_cannot_be_removed(db: PgPool) {
        let anna = create(&db, &for_tests(), &owner("anna")).await.unwrap();
        for statement in [
            "UPDATE users SET role = 'admin' WHERE id = $1",
            "UPDATE users SET deactivated = true WHERE id = $1",
            "DELETE FROM users WHERE id = $1",
        ] {
            let result = sqlx::query(statement).bind(anna).execute(&db).await;
            assert!(result.is_err(), "{statement} succeeded");
        }
        assert_eq!(role(&db, anna).await, "owner");
    }
}
