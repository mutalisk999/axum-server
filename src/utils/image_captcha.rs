use rand::seq::SliceRandom;

/// 1 = digits, 2 = letters, else = alphanumeric. Uses the OS RNG so codes are
/// unpredictable (mirrors the Python `secrets`-based generator).
pub fn generate_random_string(gen_type: u8, size: usize) -> String {
    const DIGITS: &[u8] = b"0123456789";
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let pool: Vec<u8> = match gen_type {
        1 => DIGITS.to_vec(),
        2 => LETTERS.to_vec(),
        _ => [DIGITS, LETTERS].concat(),
    };
    let mut rng = rand::thread_rng();
    (0..size)
        .map(|_| *pool.choose(&mut rng).unwrap() as char)
        .collect()
}

/// Returns (code, "data:image/png;base64,...") or None if rendering failed.
pub fn get_image_captcha_base64() -> Option<(String, String)> {
    let mut c = captcha::Captcha::new();
    c.add_chars(4).view(100, 40);
    let code = c.chars_as_string();
    c.as_base64()
        .map(|b64| (code, format!("data:image/png;base64,{b64}")))
}
