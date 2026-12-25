use super::{definition_filed, drawing};
use crate::editors::sexpr::parse;

#[test]
fn a_definition_is_laid_out_two_deep() {
    let text = definition_filed(&parse(r#"(symbol "A:R" (power global) (symbol "R_1_1" (x 1)))"#).unwrap());
    assert_eq!(text, "(symbol \"A:R\"\n\t\t\t(power global)\n\t\t\t(symbol \"R_1_1\"\n\t\t\t\t(x 1)\n\t\t\t)\n\t\t)");
}

#[test]
fn a_drawing_is_the_same_in_every_file_version() {
    let now = r#"(symbol "A:R" (property "Value" "x") (symbol "R_0_1") (symbol "R_1_1" (circle (center 0 0.50)) (pin a b (at 1 2) hide (number "1" (id 2)))))"#;
    let same = r#"(symbol "A:R" (in_bom yes) (symbol "R_1_1" (pin a b (at 1.0 2) (hide yes) (number "1")) (circle (center 0 0.5))))"#;
    let of = |text: &str| drawing(&parse(text).unwrap());
    assert_eq!(of(now), of(same));
    assert_ne!(of(now), of(&same.replace("1.0 2", "1 3")));
    assert_ne!(of(now), of(&same.replace("(hide yes)", "")));
}
