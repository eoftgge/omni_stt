use super::TextCursor;

#[test]
fn only_new_text_is_passed_on() {
    let mut cursor = TextCursor::default();

    assert_eq!(cursor.advance("Добрый".as_bytes()), "Добрый");
    assert_eq!(cursor.advance("Добрый".as_bytes()), "");
    assert_eq!(cursor.advance("Добрый день".as_bytes()), " день");
}

#[test]
fn half_a_character_waits_for_the_rest() {
    let mut cursor = TextCursor::default();
    let text = "да".as_bytes();

    assert_eq!(cursor.advance(&text[..3]), "д");
    assert_eq!(cursor.advance(text), "а");
}

#[test]
fn a_broken_byte_does_not_hold_up_the_text() {
    let mut cursor = TextCursor::default();

    assert_eq!(cursor.advance(b"a\xffb"), "a\u{fffd}b");
    assert_eq!(cursor.advance(b"a\xffbc"), "c");
}
