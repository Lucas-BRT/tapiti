#![expect(
    clippy::empty_enums,
    reason = "topcoat module_param! expands to an empty marker enum"
)]

pub(crate) mod _page;

use topcoat::router::module_param;

// The page being read: /docs/model, /docs/roadmap, …
module_param!(pub(crate) slug);
