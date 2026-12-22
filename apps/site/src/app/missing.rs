//! Every address that matches no page: the leaf chamber, with a 404.

pub(crate) mod _page;

topcoat::router::segment!(kind: CatchAll, rename: "path");
