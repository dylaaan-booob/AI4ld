// Only a constant alias is public Keychain metadata. Both fields are secret.
use security_framework::os::macos::keychain::SecKeychain;

pub enum Keychain {
    System(String),
    #[cfg(feature = "desktop-test")]
    Mock(Option<Vec<u8>>),
}

const ACCOUNT: &str = "CAS";
const ITEM_NOT_FOUND: i32 = -25300;
const UNREADABLE: &str = "无法读取系统钥匙串，请检查桌面应用的访问权限";
const SAVE_FAILED: &str = "无法将凭据保存到系统钥匙串";

#[cfg(not(feature = "desktop-test"))]
fn open() -> Result<SecKeychain, &'static str> {
    SecKeychain::default().map_err(|_| UNREADABLE)
}

// A temporary HOME has no default keychain. Use a dedicated, non-login
// keychain in that directory, never change the user's default or use it here.
#[cfg(feature = "desktop-test")]
fn open() -> Result<SecKeychain, &'static str> {
    use security_framework::os::macos::keychain::CreateOptions;
    let passphrase = std::env::var("AI4LD_KEYCHAIN_SAMPLE").map_err(|_| UNREADABLE)?;
    let home = std::path::PathBuf::from(std::env::var_os("HOME").ok_or(UNREADABLE)?);
    if !home.join("AI4LD_DESKTOP_SAMPLE").is_file() {
        return Err(UNREADABLE);
    }
    let path = home.join("review.keychain-db");
    let mut keychain = if path.exists() {
        SecKeychain::open(&path)
    } else {
        CreateOptions::new().password(&passphrase).create(&path)
    }
    .map_err(|_| UNREADABLE)?;
    keychain.unlock(Some(&passphrase)).map_err(|_| UNREADABLE)?;
    Ok(keychain)
}

impl Keychain {
    pub fn read(&self) -> Result<Option<Vec<u8>>, &'static str> {
        let service = match self {
            Self::System(service) => service,
            #[cfg(feature = "desktop-test")]
            Self::Mock(data) => {
                if std::env::var_os("AI4LD_TEST_VAULT_UNAVAILABLE").is_some() {
                    return Err(UNREADABLE);
                }
                return Ok(data.clone());
            }
        };
        match open()?.find_generic_password(service, ACCOUNT) {
            Ok((bytes, _)) => Ok(Some(bytes.to_vec())),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(_) => Err(UNREADABLE),
        }
    }

    pub fn write(&mut self, value: Option<Vec<u8>>) -> Result<(), &'static str> {
        let service = match self {
            Self::System(service) => service,
            #[cfg(feature = "desktop-test")]
            Self::Mock(data) => {
                if std::env::var_os("AI4LD_TEST_VAULT_UNAVAILABLE").is_some() {
                    return Err(SAVE_FAILED);
                }
                *data = value;
                return Ok(());
            }
        };
        let keychain = open()?;
        if let Some(bytes) = value {
            return keychain
                .set_generic_password(service, ACCOUNT, &bytes)
                .map_err(|_| SAVE_FAILED);
        }
        // SecKeychainItem::delete discards OSStatus. Verify absence explicitly.
        if let Ok((_, item)) = keychain.find_generic_password(service, ACCOUNT) {
            item.delete();
        }
        match keychain.find_generic_password(service, ACCOUNT) {
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
            _ => Err("无法从系统钥匙串删除凭据"),
        }
    }
}
