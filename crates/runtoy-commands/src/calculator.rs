//! A small, dependency-free expression evaluator for the calculator command.
//!
//! Grammar (lowest to highest precedence):
//!
//! expression := additive
//! additive   := multiplicative (('+' | '-') multiplicative)*
//! multiplicative := unary (('*' | '/' | '%') unary)*
//! unary      := ('-' | '+') unary | power
//! power      := primary ('^' unary)?     -- right associative
//! primary    := number | constant | name '(' args ')' | '(' expression ')'
//!
//! Two deliberate choices:
//!
//! * `-2^2` is `-4`, not `4`. Unary minus binds looser than `^`.
//! * `2^3^2` is `512` (right associative), matching mathematical convention.
//!
//! Nothing here panics on bad input: every failure is a `CalcError`.

use std::fmt;

/// Why an expression could not be evaluated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalcError {
    /// No input at all.
    Empty,
    /// A character that cannot start any token.
    UnexpectedChar(char, usize),
    /// A digit run that does not parse as a number.
    BadNumber(String),
    /// The input ended in the middle of something.
    UnexpectedEnd,
    /// Something was left over after a complete expression, e.g. `1 2`.
    TrailingInput(String),
    /// An unknown name was used as a function or constant.
    UnknownName(String),
    /// A function was called with the wrong number of arguments.
    BadArity {
        /// Function name.
        name: String,
        /// How many arguments were supplied.
        got: usize,
        /// How many the function needs.
        want: usize,
    },
    /// Division or modulo by zero.
    DivisionByZero,
    /// A function returning a value outside its domain, e.g. `sqrt(-1)`.
    Domain(String),
    /// The result is not a finite number.
    NotFinite,
    /// A parenthesis was never closed.
    UnclosedParen,
    /// A `)` with no matching `(`.
    UnmatchedParen,
}

impl fmt::Display for CalcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CalcError::Empty => write!(f, "empty expression"),
            CalcError::UnexpectedChar(c, i) => {
                write!(f, "unexpected character {:?} at position {}", c, i)
            }
            CalcError::BadNumber(s) => write!(f, "invalid number {:?}", s),
            CalcError::UnexpectedEnd => write!(f, "unexpected end of expression"),
            CalcError::TrailingInput(s) => write!(f, "unexpected trailing input {:?}", s),
            CalcError::UnknownName(s) => write!(f, "unknown name {:?}", s),
            CalcError::BadArity { name, got, want } => {
                write!(f, "{}() takes {} argument(s), got {}", name, want, got)
            }
            CalcError::DivisionByZero => write!(f, "division by zero"),
            CalcError::Domain(s) => write!(f, "argument out of domain: {}", s),
            CalcError::NotFinite => write!(f, "result is not a finite number"),
            CalcError::UnclosedParen => write!(f, "missing closing parenthesis"),
            CalcError::UnmatchedParen => write!(f, "unmatched closing parenthesis"),
        }
    }
}

impl std::error::Error for CalcError {}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Comma,
}

fn tokenize(input: &str) -> Result<Vec<Token>, CalcError> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];

        if c.is_whitespace() {
            i += 1;
            continue;
        }

        let starts_number = c.is_ascii_digit()
            || (c == '.' && matches!(chars.get(i + 1), Some(d) if d.is_ascii_digit()));
        if starts_number {
            let start = i;

            let radix_next = chars.get(i + 1).copied();
            let is_radix = c == '0'
                && matches!(
                    radix_next,
                    Some('x') | Some('X') | Some('b') | Some('B') | Some('o') | Some('O')
                );
            if is_radix {
                let radix_char = radix_next.unwrap_or('x');
                i += 2;
                let digits_start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let raw: String = chars[digits_start..i].iter().collect();
                let cleaned: String = raw.chars().filter(|ch| *ch != '_').collect();
                let radix = match radix_char {
                    'x' | 'X' => 16,
                    'b' | 'B' => 2,
                    _ => 8,
                };
                match u128::from_str_radix(&cleaned, radix) {
                    Ok(v) => out.push(Token::Number(v as f64)),
                    Err(_) => {
                        return Err(CalcError::BadNumber(chars[start..i].iter().collect()));
                    }
                }
                continue;
            }

            let mut seen_dot = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch.is_ascii_digit() || ch == '_' {
                    i += 1;
                } else if ch == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }

            if matches!(chars.get(i), Some('e') | Some('E')) {
                let save = i;
                let mut j = i + 1;
                if matches!(chars.get(j), Some('+') | Some('-')) {
                    j += 1;
                }
                if matches!(chars.get(j), Some(d) if d.is_ascii_digit()) {
                    i = j;
                    while matches!(chars.get(i), Some(d) if d.is_ascii_digit()) {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }

            let raw: String = chars[start..i].iter().collect();
            let cleaned: String = raw.chars().filter(|ch| *ch != '_').collect();
            match cleaned.parse::<f64>() {
                Ok(v) => out.push(Token::Number(v)),
                Err(_) => return Err(CalcError::BadNumber(raw)),
            }
            continue;
        }

        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            out.push(Token::Ident(name.to_lowercase()));
            continue;
        }

        let tok = match c {
            '+' => Token::Plus,
            '-' => Token::Minus,
            '*' => Token::Star,
            '/' => Token::Slash,
            '%' => Token::Percent,
            '^' => Token::Caret,
            '(' => Token::LParen,
            ')' => Token::RParen,
            ',' => Token::Comma,
            other => return Err(CalcError::UnexpectedChar(other, i)),
        };
        out.push(tok);
        i += 1;
    }

    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, want: &Token) -> bool {
        if self.peek() == Some(want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn additive(&mut self) -> Result<f64, CalcError> {
        let mut lhs = self.multiplicative()?;
        loop {
            if self.eat(&Token::Plus) {
                lhs += self.multiplicative()?;
            } else if self.eat(&Token::Minus) {
                lhs -= self.multiplicative()?;
            } else {
                return Ok(lhs);
            }
        }
    }

    fn multiplicative(&mut self) -> Result<f64, CalcError> {
        let mut lhs = self.unary()?;
        loop {
            if self.eat(&Token::Star) {
                lhs *= self.unary()?;
            } else if self.eat(&Token::Slash) {
                let rhs = self.unary()?;
                if rhs == 0.0 {
                    return Err(CalcError::DivisionByZero);
                }
                lhs /= rhs;
            } else if self.eat(&Token::Percent) {
                let rhs = self.unary()?;
                if rhs == 0.0 {
                    return Err(CalcError::DivisionByZero);
                }
                lhs %= rhs;
            } else {
                return Ok(lhs);
            }
        }
    }

    fn unary(&mut self) -> Result<f64, CalcError> {
        if self.eat(&Token::Minus) {
            return Ok(-self.unary()?);
        }
        if self.eat(&Token::Plus) {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Result<f64, CalcError> {
        let base = self.primary()?;
        if self.eat(&Token::Caret) {
            let exp = self.unary()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }

    fn primary(&mut self) -> Result<f64, CalcError> {
        match self.next() {
            None => Err(CalcError::UnexpectedEnd),
            Some(Token::Number(v)) => Ok(v),
            Some(Token::LParen) => {
                let v = self.additive()?;
                if !self.eat(&Token::RParen) {
                    return Err(CalcError::UnclosedParen);
                }
                Ok(v)
            }
            Some(Token::RParen) => Err(CalcError::UnmatchedParen),
            Some(Token::Ident(name)) => {
                if self.eat(&Token::LParen) {
                    let mut args = Vec::new();
                    if !self.eat(&Token::RParen) {
                        loop {
                            args.push(self.additive()?);
                            if self.eat(&Token::Comma) {
                                continue;
                            }
                            if self.eat(&Token::RParen) {
                                break;
                            }
                            return Err(CalcError::UnclosedParen);
                        }
                    }
                    call_function(&name, &args)
                } else {
                    constant(&name)
                }
            }
            Some(other) => Err(CalcError::TrailingInput(format!("{:?}", other))),
        }
    }
}

fn constant(name: &str) -> Result<f64, CalcError> {
    match name {
        "pi" => Ok(std::f64::consts::PI),
        "e" => Ok(std::f64::consts::E),
        "tau" => Ok(std::f64::consts::TAU),
        _ => Err(CalcError::UnknownName(name.to_string())),
    }
}

fn arity(name: &str, args: &[f64], want: usize) -> Result<(), CalcError> {
    if args.len() != want {
        return Err(CalcError::BadArity {
            name: name.to_string(),
            got: args.len(),
            want,
        });
    }
    Ok(())
}

fn call_function(name: &str, args: &[f64]) -> Result<f64, CalcError> {
    match name {
        "sin" => {
            arity(name, args, 1)?;
            Ok(args[0].sin())
        }
        "cos" => {
            arity(name, args, 1)?;
            Ok(args[0].cos())
        }
        "tan" => {
            arity(name, args, 1)?;
            Ok(args[0].tan())
        }
        "asin" => {
            arity(name, args, 1)?;
            let x = args[0];
            if !(-1.0..=1.0).contains(&x) {
                return Err(CalcError::Domain(format!("asin({})", x)));
            }
            Ok(x.asin())
        }
        "acos" => {
            arity(name, args, 1)?;
            let x = args[0];
            if !(-1.0..=1.0).contains(&x) {
                return Err(CalcError::Domain(format!("acos({})", x)));
            }
            Ok(x.acos())
        }
        "atan" => {
            arity(name, args, 1)?;
            Ok(args[0].atan())
        }
        "sqrt" => {
            arity(name, args, 1)?;
            let x = args[0];
            if x < 0.0 {
                return Err(CalcError::Domain(format!("sqrt({})", x)));
            }
            Ok(x.sqrt())
        }
        "ln" => {
            arity(name, args, 1)?;
            let x = args[0];
            if x <= 0.0 {
                return Err(CalcError::Domain(format!("ln({})", x)));
            }
            Ok(x.ln())
        }
        "log" | "log10" => {
            arity(name, args, 1)?;
            let x = args[0];
            if x <= 0.0 {
                return Err(CalcError::Domain(format!("log({})", x)));
            }
            Ok(x.log10())
        }
        "log2" => {
            arity(name, args, 1)?;
            let x = args[0];
            if x <= 0.0 {
                return Err(CalcError::Domain(format!("log2({})", x)));
            }
            Ok(x.log2())
        }
        "abs" => {
            arity(name, args, 1)?;
            Ok(args[0].abs())
        }
        "round" => {
            arity(name, args, 1)?;
            Ok(args[0].round())
        }
        "floor" => {
            arity(name, args, 1)?;
            Ok(args[0].floor())
        }
        "ceil" => {
            arity(name, args, 1)?;
            Ok(args[0].ceil())
        }
        "deg" => {
            arity(name, args, 1)?;
            Ok(args[0].to_degrees())
        }
        "rad" => {
            arity(name, args, 1)?;
            Ok(args[0].to_radians())
        }
        "min" => {
            arity(name, args, 2)?;
            Ok(args[0].min(args[1]))
        }
        "max" => {
            arity(name, args, 2)?;
            Ok(args[0].max(args[1]))
        }
        "pow" => {
            arity(name, args, 2)?;
            Ok(args[0].powf(args[1]))
        }
        other => Err(CalcError::UnknownName(other.to_string())),
    }
}

/// Parse and evaluate `input`.
pub fn evaluate(input: &str) -> Result<f64, CalcError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(CalcError::Empty);
    }
    let body = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
    if body.is_empty() {
        return Err(CalcError::Empty);
    }

    let tokens = tokenize(body)?;
    let mut p = Parser { tokens, pos: 0 };
    let value = p.additive()?;
    if p.pos < p.tokens.len() {
        // A `)` that no `(` opened is a specific mistake, so it gets the
        // specific error rather than being lumped in with stray trailing input.
        if p.tokens[p.pos..].contains(&Token::RParen) {
            return Err(CalcError::UnmatchedParen);
        }
        let rest: Vec<String> = p.tokens[p.pos..]
            .iter()
            .map(|t| format!("{:?}", t))
            .collect();
        return Err(CalcError::TrailingInput(rest.join(" ")));
    }
    if !value.is_finite() {
        return Err(CalcError::NotFinite);
    }
    Ok(value)
}

/// Format a result the way a person expects to read it.
///
/// Integers lose the `.0`, and ordinary floating point noise such as
/// `0.1 + 0.2` is rounded away at 10 decimals.
pub fn format_result(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    let rounded = format!("{:.10}", value);
    let trimmed = rounded.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// True when `input` looks like something the calculator should answer.
///
/// Deliberately conservative: a bare word such as `chrome` must NOT be treated
/// as an expression, or the app launcher would stop working.
pub fn looks_like_expression(input: &str) -> bool {
    let s = input.trim();
    if s.is_empty() {
        return false;
    }
    if let Some(rest) = s.strip_prefix('=') {
        return !rest.trim().is_empty();
    }
    let mut has_digit = false;
    let mut has_operator = false;
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_digit() {
            has_digit = true;
        }
        if matches!(c, '+' | '*' | '/' | '^' | '%' | '(' | ')') {
            has_operator = true;
        }
        if c == '-' && i > 0 {
            has_operator = true;
        }
    }
    has_digit && has_operator
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(s: &str) -> f64 {
        match evaluate(s) {
            Ok(v) => v,
            Err(e) => panic!("{} should evaluate, got {}", s, e),
        }
    }

    #[test]
    fn addition() {
        assert_eq!(eval("2+2"), 4.0);
    }

    #[test]
    fn subtraction_and_spaces() {
        assert_eq!(eval(" 10 - 3 "), 7.0);
    }

    #[test]
    fn multiplication_precedence() {
        assert_eq!(eval("2+3*4"), 14.0);
    }

    #[test]
    fn parentheses() {
        assert_eq!(eval("2*(3+4)"), 14.0);
    }

    #[test]
    fn nested_parentheses() {
        assert_eq!(eval("((1+2)*(3+4))"), 21.0);
    }

    #[test]
    fn power_is_right_associative() {
        assert_eq!(eval("2^3^2"), 512.0);
    }

    #[test]
    fn unary_minus_binds_looser_than_power() {
        assert_eq!(eval("-2^2"), -4.0);
    }

    #[test]
    fn power_with_negative_exponent() {
        assert_eq!(eval("2^-1"), 0.5);
    }

    #[test]
    fn division_by_zero_is_an_error() {
        assert!(matches!(evaluate("10/0"), Err(CalcError::DivisionByZero)));
    }

    #[test]
    fn modulo_by_zero_is_an_error() {
        assert!(matches!(evaluate("10%0"), Err(CalcError::DivisionByZero)));
    }

    #[test]
    fn unclosed_paren_is_an_error() {
        assert!(matches!(evaluate("(1+2"), Err(CalcError::UnclosedParen)));
    }

    #[test]
    fn unmatched_paren_is_an_error() {
        assert!(matches!(evaluate("1+2)"), Err(CalcError::UnmatchedParen)));
    }

    #[test]
    fn sqrt_works() {
        assert_eq!(eval("sqrt(16)"), 4.0);
    }

    #[test]
    fn sqrt_of_negative_is_domain_error() {
        assert!(matches!(evaluate("sqrt(-1)"), Err(CalcError::Domain(_))));
    }

    #[test]
    fn sin_of_zero() {
        assert_eq!(eval("sin(0)"), 0.0);
    }

    #[test]
    fn hex_literal() {
        assert_eq!(eval("0xff + 1"), 256.0);
    }

    #[test]
    fn binary_literal() {
        assert_eq!(eval("0b1010"), 10.0);
    }

    #[test]
    fn scientific_notation() {
        assert_eq!(eval("1e3*2"), 2000.0);
    }

    #[test]
    fn constants_work() {
        assert!((eval("pi") - std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn multi_argument_functions() {
        assert_eq!(eval("min(3,7)"), 3.0);
        assert_eq!(eval("max(3,7)"), 7.0);
        assert_eq!(eval("pow(2,10)"), 1024.0);
    }

    #[test]
    fn bad_arity_is_reported() {
        assert!(matches!(
            evaluate("sqrt(1,2)"),
            Err(CalcError::BadArity { .. })
        ));
    }

    #[test]
    fn unknown_function_is_reported() {
        assert!(matches!(
            evaluate("frob(2)"),
            Err(CalcError::UnknownName(_))
        ));
    }

    #[test]
    fn trailing_input_is_reported() {
        assert!(matches!(evaluate("1 2"), Err(CalcError::TrailingInput(_))));
    }

    #[test]
    fn empty_input_is_reported() {
        assert!(matches!(evaluate(""), Err(CalcError::Empty)));
        assert!(matches!(evaluate("   "), Err(CalcError::Empty)));
    }

    #[test]
    fn leading_equals_is_tolerated() {
        assert_eq!(eval("=2+2"), 4.0);
    }

    #[test]
    fn floating_point_noise_is_formatted_away() {
        let v = match evaluate("0.1+0.2") {
            Ok(v) => v,
            Err(e) => panic!("should evaluate: {}", e),
        };
        assert_eq!(format_result(v), "0.3");
    }

    #[test]
    fn integers_are_formatted_without_decimal_point() {
        assert_eq!(format_result(4.0), "4");
        assert_eq!(format_result(-7.0), "-7");
        assert_eq!(format_result(0.0), "0");
    }

    #[test]
    fn zero_result_is_formatted_as_zero() {
        assert_eq!(format_result(-0.0), "0");
    }

    #[test]
    fn looks_like_expression_is_conservative() {
        assert!(looks_like_expression("2+2"));
        assert!(looks_like_expression("=1+1"));
        assert!(looks_like_expression("10/4"));
        assert!(!looks_like_expression("chrome"));
        assert!(!looks_like_expression("visual studio code"));
        assert!(!looks_like_expression(""));
    }
}
