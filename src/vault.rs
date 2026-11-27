use rusqlite::{params, Connection, TransactionBehavior};
use std::{error::Error, fs, io, path::Path, time::Duration};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    },
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub struct Login {
    pub id: i64,
    pub site: String,
    pub username: String,
}

#[derive(serde::Deserialize)]
pub struct Draft {
    #[serde(rename = "url")]
    pub site: String,
    pub username: String,
    pub password: String,
}

pub struct Vault(Connection);

impl Vault {
    pub fn open() -> Result<Self> {
        let dir = dirs::data_local_dir().ok_or("LOCALAPPDATA недоступна")?.join("Silent");
        fs::create_dir_all(&dir)?;
        Self::open_at(&dir.join("vault.sqlite"))
    }

    fn open_at(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_millis(250))?;
        db.execute_batch(
            "PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS logins (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 site TEXT NOT NULL,
                 username TEXT NOT NULL,
                 secret BLOB NOT NULL,
                 UNIQUE (site, username)
             );",
        )?;
        Ok(Self(db))
    }

    pub fn list(&self) -> Result<Vec<Login>> {
        let mut query = self.0.prepare(
            "SELECT id,site,username FROM logins ORDER BY site,username",
        )?;
        let rows = query.query_map([], |row| {
            Ok(Login { id: row.get(0)?, site: row.get(1)?, username: row.get(2)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn password(&self, id: i64) -> Result<String> {
        let bytes: Vec<u8> =
            self.0.query_row("SELECT secret FROM logins WHERE id=?1", [id], |r| r.get(0))?;
        let clear = crypt(&bytes, false)?;
        Ok(String::from_utf8(clear)?)
    }

    pub fn add(&mut self, drafts: Vec<Draft>) -> Result<(usize, usize)> {
        let transaction = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut inserted = 0;
        let mut invalid = 0;
        for entry in drafts {
            let Some(site) = normalize_site(&entry.site).filter(|_| !entry.password.is_empty()) else {
                invalid += 1;
                continue;
            };
            let exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM logins WHERE site=?1 AND username=?2)",
                params![site, entry.username],
                |row| row.get(0),
            )?;
            if !exists {
                let secret = crypt(entry.password.as_bytes(), true)?;
                inserted += transaction.execute(
                    "INSERT INTO logins(site,username,secret) VALUES(?1,?2,?3)",
                    params![site, entry.username, secret],
                )?;
            }
        }
        transaction.commit()?;
        Ok((inserted, invalid))
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.0.execute("DELETE FROM logins WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn clear(&self) -> Result<()> {
        self.0.execute("DELETE FROM logins", [])?;
        Ok(())
    }
}

fn normalize_site(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    let url = if text.contains("://") {
        url::Url::parse(text).ok()?
    } else {
        url::Url::parse(&format!("https://{text}")).ok()?
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host() || !url.username().is_empty() || url.password().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

pub fn import_dialog() -> std::result::Result<Option<(usize, usize)>, String> {
    rfd::FileDialog::new().add_filter("CSV", &["csv"]).pick_file()
        .map(|path| {
            let drafts = read_csv(&path)?;
            Vault::open().and_then(|mut vault| vault.add(drafts))
                .map_err(|error| error.to_string())
        })
        .transpose()
}

fn read_csv(path: &Path) -> std::result::Result<Vec<Draft>, String> {
    use io::Read;
    const LIMIT: u64 = 4 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(path).and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("Не удалось прочитать CSV: {e}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("Файл CSV превышает 4 МБ.".into());
    }
    let invalid = "Некорректный CSV. Ожидаются заголовки url, username и password.";
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    let headers = reader.headers().map_err(|_| invalid)?;
    for field in ["url", "username", "password"] {
        if headers.iter().filter(|name| *name == field).count() != 1 {
            return Err(invalid.into());
        }
    }
    let mut drafts = Vec::new();
    for row in reader.deserialize::<Draft>() {
        let entry = row.map_err(|_| invalid)?;
        if drafts.len() == 10_000 || entry.site.len() > 16384
            || entry.username.len() > 4096 || entry.password.len() > 16384 {
            return Err("Превышен лимит CSV на число записей или длину поля.".into());
        }
        drafts.push(entry);
    }
    Ok(drafts)
}

struct DpapiOutput(CRYPT_INTEGER_BLOB);

impl Drop for DpapiOutput {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // DPAPI returns a LocalAlloc buffer. Clear it before releasing it.
            unsafe {
                for byte in 0..self.0.cbData as usize {
                    self.0.pbData.add(byte).write_volatile(0);
                }
                let _ = LocalFree(HLOCAL(self.0.pbData.cast()));
            }
        }
    }
}

fn crypt(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = DpapiOutput(CRYPT_INTEGER_BLOB::default());
    // DPAPI reads input for the duration of this call and allocates the returned blob.
    unsafe {
        if encrypt {
            CryptProtectData(&input, PCWSTR::null(), None, None, None,
                CRYPTPROTECT_UI_FORBIDDEN, &mut output.0)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None,
                CRYPTPROTECT_UI_FORBIDDEN, &mut output.0)?;
        }
        if output.0.pbData.is_null() || output.0.cbData == 0 {
            return Err("Windows DPAPI вернула пустые данные".into());
        }
        Ok(std::slice::from_raw_parts(output.0.pbData, output.0.cbData as usize).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ambiguous_csv_headers_and_oversized_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.csv");
        for data in [
            "url,password,password\n".to_owned(),
            format!("url,username,password\nhttps://example.org,u,{}", "x".repeat(16385)),
        ] {
            fs::write(&path, data).unwrap();
            assert!(read_csv(&path).is_err());
        }
    }
    #[test]
    fn imports_quoted_csv_and_stores_only_encrypted_password() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("logins.csv");
        fs::write(&file, "\u{feff}name,url,username,password\r\nTest,https://example.org/login,user,\" secret,\"\"123\"\" \"\r\n").unwrap();
        let path = dir.path().join("vault.sqlite");
        let mut vault = Vault::open_at(&path).unwrap();
        assert_eq!(vault.add(read_csv(&file).unwrap()).unwrap(), (1, 0));
        assert_eq!(vault.add(read_csv(&file).unwrap()).unwrap(), (0, 0));
        let logins = vault.list().unwrap();
        let secret = " secret,\"123\" ";
        assert_eq!(logins[0].site, "https://example.org");
        assert_eq!(vault.password(logins[0].id).unwrap(), secret);
        assert!(!fs::read(&path).unwrap().windows(secret.len()).any(|chunk| chunk == secret.as_bytes()));
        vault.delete(logins[0].id).unwrap();
        assert!(vault.list().unwrap().is_empty());
    }
}
