//! What the ontology review of 0.4.38 found in W199 (S3, S4), said through `lorefile validate` as anybody runs it: the
//! fields and names are the reviewer's own, with made-up companies.

use std::path::{Path, PathBuf};
use std::process::Command;

fn space(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-notes-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&d);
    for (f, t) in [("ontology.yaml", "name: globex\nformat: 5\ndescription: What Globex sells.\n")].iter().chain(files) {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }
    d
}

/// The W199 warnings of a space.
fn w199(dir: &Path) -> Vec<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--dir", dir.to_str().unwrap(), "--json", "validate"]).output().unwrap();
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{}: {}", e, String::from_utf8_lossy(&out.stdout)));
    let mut found = Vec::new();
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        if v["code"] == "W199" {
            out.push(v["message"].as_str().unwrap_or("").to_string());
        }
        v.as_array().into_iter().flatten().for_each(|x| walk(x, out));
        v.as_object().into_iter().flat_map(|o| o.values()).for_each(|x| walk(x, out));
    }
    walk(&j, &mut found);
    let _ = std::fs::remove_dir_all(dir);
    found
}

#[test]
fn an_ordinary_row_is_no_list_of_sources_and_a_real_one_is() {
    let service = "entity: Service\nproperties: { service_id: { type: string, key: true }, owner: string, database: string, platform: string }\ninstances:\n  - { service_id: checkout, owner: Dana, database: Postgres, platform: Kubernetes }\n";
    let asset = "entity: CreativeAsset\nproperties: { asset_id: { type: string, key: true }, platform: string, file: string }\ninstances:\n  - { asset_id: a1, platform: TikTok, file: summer_hook_v3.mp4 }\n";
    assert_eq!(w199(&space("quiet", &[("types/s.yaml", service), ("types/a.yaml", asset)])), Vec::<String>::new());
    let systems = "entity: Systems\nproperties: { id: { type: string, key: true }, system: string, database: string, table: string }\ninstances:\n  - { id: a, system: SQL Server, database: MES, table: WorkOrders }\n";
    let said = w199(&space("real", &[("types/s.yaml", systems)]));
    assert_eq!(said, ["Systems keeps where data lives as a note (SQL Server; `WorkOrders`), and no check, search or query reads a note: this space has no source. Each system belongs in a source, and each entity is connected to its table there"]);
}

/// A bare source says which warehouse it is and none of the tables, so the note still holds facts nothing else does.
#[test]
fn a_note_is_not_over_while_a_table_is_only_there() {
    let audit = "entity: SourceAudit\nproperties: { audit_id: { type: string, key: true }, connections: string, tables: string }\ninstances:\n  - { audit_id: a1, connections: BigQuery, tables: \"globex_dw.orders, globex_dw.ads_daily\" }\n";
    let bare = ("sources/w.yaml", "connection: globex_warehouse\nkind: bigquery\ndescription: Their warehouse.\n");
    assert_eq!(w199(&space("bare", &[("types/a.yaml", audit), bare])).len(), 1);
    let bound = |n: &str, t: &str| format!("entity: {}\ndescription: One row.\nproperties: {{ id: {{ type: string, key: true }} }}\nsource: {{ connection: globex_warehouse, table: {} }}\n", n, t);
    let (o, d) = (bound("Order", "globex_dw.orders"), bound("AdDay", "globex_dw.ads_daily"));
    assert_eq!(w199(&space("bound", &[("types/a.yaml", audit), bare, ("types/o.yaml", &o), ("types/d.yaml", &d)])), Vec::<String>::new());
}
