//! The desktop client persists its last route per account. Only read navigation keys.
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr::null_mut,
};

// Windows ships WinSQLite3. No additional DLL or external process is needed.
#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        file: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, col: c_int) -> *const c_char;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
}
const READONLY: i32 = 1;
const ROW: i32 = 100;
const QUERY: &CStr = c"SELECT r.value FROM settings r JOIN settings owner
 ON r.scope='electron-owner-atoms:' || trim(owner.value,'\"')
 WHERE owner.scope='global' AND owner.key='electron-renderer-content-owner'
 AND r.key='desktop-last-route-v1'";

#[derive(Clone, Default, Debug, PartialEq)]
pub enum Route {
    Local(String),
    Other,
    #[default]
    Unavailable,
}
fn parse(raw: &str) -> Route {
    // Sidebar navigation can wrap the path in an object with row metadata.
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Route::Unavailable;
    };
    let Some(path) = value.as_str().or_else(|| value.get("route")?.as_str()) else {
        return Route::Unavailable;
    };
    let Some(local) = path.strip_prefix("/local/") else {
        return Route::Other;
    };
    let id = local.split(['/', '?', '#']).next().unwrap_or("");
    if id.is_empty() {
        Route::Other
    } else {
        Route::Local(id.to_owned())
    }
}

pub fn read(file: &Path) -> Route {
    let Ok(path) = CString::new(file.to_string_lossy().as_bytes()) else {
        return Route::Unavailable;
    };
    let mut db = null_mut();
    let mut stmt = null_mut();
    let mut route = Route::Unavailable;
    // SAFETY: SQLite owns both handles and the column buffer. Parse into an owned
    // string before finalizing the statement. Never hold a transaction between polls.
    unsafe {
        if sqlite3_open_v2(path.as_ptr(), &mut db, READONLY, std::ptr::null()) == 0
            && sqlite3_prepare_v2(db, QUERY.as_ptr(), -1, &mut stmt, null_mut()) == 0
            && sqlite3_step(stmt) == ROW
        {
            let value = sqlite3_column_text(stmt, 0);
            if !value.is_null()
                && let Ok(raw) = CStr::from_ptr(value).to_str()
            {
                route = parse(raw)
            }
        }
        if !stmt.is_null() {
            sqlite3_finalize(stmt);
        }
        if !db.is_null() {
            sqlite3_close(db);
        }
    }
    route
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_paths() {
        assert_eq!(parse(r#""/local/abc?x=1""#), Route::Local("abc".into()));
        assert_eq!(parse(r#""/local/""#), Route::Other);
        assert_eq!(parse(r#""/settings""#), Route::Other);
        assert_eq!(parse("bad"), Route::Unavailable);
    }
    #[test]
    fn sidebar_route_matches_plain_route() {
        let sidebar =
            r#"{"route":"/local/abc?x=1","row":{"sidebarThreadLocationId":"unified-project:xyz"}}"#;
        assert_eq!(parse(sidebar), Route::Local("abc".into()));
        assert_eq!(parse(sidebar), parse(r#""/local/abc""#));
        assert_eq!(parse(r#"{"route":"/settings"}"#), Route::Other);
    }

    #[test]
    fn malformed_routes_do_not_select_a_thread() {
        for raw in [
            r#"{"row":{}}"#,
            r#"{"route":null}"#,
            r#"{"route":42}"#,
            "[]",
            "null",
        ] {
            assert_eq!(parse(raw), Route::Unavailable);
        }
    }

    #[test]
    fn missing_db_is_never_created() {
        let path = std::env::temp_dir().join(format!("tm-missing-{}.sqlite", std::process::id()));
        assert_eq!(read(&path), Route::Unavailable);
        assert!(!path.exists());
    }
}
