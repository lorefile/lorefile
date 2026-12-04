//! A Rust program that asks a space a question with the Lorefile library, no second process:
//! may support refund ORD-1007 for each of two customers? Run it from the repository with
//!
//!     cargo run --example check_refund
//!
//! or give it another copy of the ecommerce example: `cargo run --example check_refund -- <folder>`.
//! It prints the verdict and what stopped it. The app itself refunds; Lorefile never does.

use lorefile::{Inputs, Space, Verdict};

fn main() -> Result<(), lorefile::Error> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/examples/ecommerce").to_string());
    let space = Space::load(&dir)?;
    // the card lives in the payments warehouse: the app fetched it with its own connector
    let card = serde_json::json!({ "payment_method_id": "PM-88213", "customer_id": "CUS-0107", "kind": "card", "status": "active" });
    for customer in ["CUS-0107", "CUS-0103"] {
        let inputs = Inputs::new().set("order", "ORD-1007").set("rma", "RET-501").set("payment_method", card.clone()).set("customer", customer);
        let check = space.check("refund_order", &inputs)?;
        println!("{}: {:?}: {}", customer, check.verdict, check.summary);
        for r in check.results.iter().filter(|r| !r.passed) {
            println!("  {} {}: {}", r.id, r.name, r.message);
        }
        if !check.requires_approval_from.is_empty() {
            println!("  ask first: {}", check.requires_approval_from);
        }
        if check.verdict == Verdict::Pass {
            println!("  the app may refund now");
        }
    }
    Ok(())
}
