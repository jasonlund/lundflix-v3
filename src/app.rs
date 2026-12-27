use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::domain::catalog::ImportImdb;
use crate::domain::downloads::commands::SyncDownloads;
use crate::http::middleware::{HandleInertiaRequests, example_middleware};
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_commands(|commands, _| {
            commands.add::<ImportImdb>();
            commands.add::<SyncDownloads>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            // Ploi's NGINX runs on the same server and passes each request on from there...
            middleware.trust_proxies(["127.0.0.1"]);

            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests))
                    .append(example_middleware);
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
