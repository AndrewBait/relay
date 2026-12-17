use hmac::{Hmac, Mac};
use sha2::Sha256;
use uuid::Uuid;

type Sign = Hmac<Sha256>;
fn mac(key: &[u8]) -> Sign {
    Sign::new_from_slice(key).expect("HMAC supports arbitrary key sizes")
}
pub fn derive(key: &[u8], endpoint: Uuid, version: i32) -> String {
    let mut signer = mac(key);
    signer.update(format!("relay-v1/{endpoint}/{version}").as_bytes());
    hex::encode(signer.finalize().into_bytes())
}
fn signed(key: &str, timestamp: i64, id: &str, body: &[u8]) -> Sign {
    let mut m = mac(key.as_bytes());
    m.update(format!("{timestamp}.{id}.").as_bytes());
    m.update(body);
    m
}
pub fn sign(key: &str, ts: i64, id: &str, body: &[u8]) -> String {
    hex::encode(signed(key, ts, id, body).finalize().into_bytes())
}
pub fn verify(key: &str, now: i64, ts: i64, id: &str, body: &[u8], sig: &str) -> bool {
    ts.abs_diff(now) <= 300
        && sig.len() == 64
        && hex::decode(sig)
            .is_ok_and(|bytes| signed(key, ts, id, body).verify_slice(&bytes).is_ok())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticity_and_clock_skew() {
        let value = sign("key", 99, "ev", b"payload");
        assert!(verify("key", 99, 99, "ev", b"payload", &value));
        assert!(!verify("key", 400, 99, "ev", b"payload", &value));
        assert!(!verify("bad", 99, 99, "ev", b"payload", &value));
        assert!(!verify("key", 99, 99, "ev", b"payloae", &value));
        assert!(!verify("key", 99, 99, "ev", b"payload", "invalid"));
        assert!(!verify("key", 99, i64::MIN, "ev", b"payload", &value));
    }
}
