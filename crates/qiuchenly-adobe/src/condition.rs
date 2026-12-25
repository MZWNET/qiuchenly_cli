//! Evaluation of Adobe package installation condition expressions.

use version_compare::Cmp;

use crate::{AdobeError, Result};

pub(crate) fn matches(
    condition: &str,
    language: &str,
    architecture: &str,
    os_version: &str,
) -> Result<bool> {
    if condition.trim().is_empty() {
        return Ok(true);
    }
    let tokens = tokenize(condition)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        condition,
    };
    let value = parser.parse_or(language, architecture, os_version)?;
    if parser.pos != parser.tokens.len() {
        return Err(AdobeError::InvalidCondition(format!(
            "条件表达式存在多余内容: {condition}"
        )));
    }
    Ok(value)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Var(String),
    Lit(String),
    LParen,
    RParen,
    Eq,
    Ne,
    Ge,
    Gt,
    Le,
    Lt,
    And,
    Or,
}

fn syntax_error(condition: &str) -> AdobeError {
    AdobeError::InvalidCondition(format!("条件表达式语法错误: {condition}"))
}

fn scan_variable(chars: &[char], start: usize, condition: &str) -> Result<(Token, usize)> {
    let Some(len) = chars[start + 1..].iter().position(|&c| c == ']') else {
        return Err(AdobeError::InvalidCondition(format!(
            "条件表达式存在未闭合的变量: {condition}"
        )));
    };
    let name: String = chars[start + 1..start + 1 + len].iter().collect();
    if name.is_empty() {
        return Err(AdobeError::InvalidCondition(format!(
            "条件表达式存在空变量: {condition}"
        )));
    }
    Ok((Token::Var(name), start + len + 2))
}

fn scan_operator(chars: &[char], i: usize, condition: &str) -> Result<(Token, usize)> {
    let next = chars.get(i + 1).copied();
    let (token, width) = match (chars[i], next) {
        ('(', _) => (Token::LParen, 1),
        (')', _) => (Token::RParen, 1),
        ('=', Some('=')) => (Token::Eq, 2),
        ('!', Some('=')) => (Token::Ne, 2),
        ('>', Some('=')) => (Token::Ge, 2),
        ('>', _) => (Token::Gt, 1),
        ('<', Some('=')) => (Token::Le, 2),
        ('<', _) => (Token::Lt, 1),
        ('&', Some('&')) => (Token::And, 2),
        ('|', Some('|')) => (Token::Or, 2),
        _ => return Err(syntax_error(condition)),
    };
    Ok((token, i + width))
}

fn tokenize(condition: &str) -> Result<Vec<Token>> {
    let chars: Vec<char> = condition.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let (token, next) = match c {
            '[' => scan_variable(&chars, i, condition)?,
            '(' | ')' | '=' | '!' | '>' | '<' | '&' | '|' => scan_operator(&chars, i, condition)?,
            _ => {
                let start = i;
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && !matches!(
                        chars[i],
                        '[' | ']' | '(' | ')' | '=' | '!' | '>' | '<' | '&' | '|'
                    )
                {
                    i += 1;
                }
                (Token::Lit(chars[start..i].iter().collect()), i)
            }
        };
        tokens.push(token);
        i = next;
    }
    if tokens.is_empty() {
        return Err(AdobeError::InvalidCondition(format!(
            "条件表达式为空: {condition}"
        )));
    }
    Ok(tokens)
}

enum VersionOp {
    Ge,
    Gt,
    Le,
    Lt,
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    condition: &'a str,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn advance(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos)?.clone();
        self.pos += 1;
        Some(token)
    }

    fn parse_or(&mut self, language: &str, architecture: &str, os_version: &str) -> Result<bool> {
        let mut value = self.parse_and(language, architecture, os_version)?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos += 1;
            let right = self.parse_and(language, architecture, os_version)?;
            value = value || right;
        }
        Ok(value)
    }

    fn parse_and(&mut self, language: &str, architecture: &str, os_version: &str) -> Result<bool> {
        let mut value = self.parse_primary(language, architecture, os_version)?;
        while matches!(self.peek(), Some(Token::And)) {
            self.pos += 1;
            let right = self.parse_primary(language, architecture, os_version)?;
            value = value && right;
        }
        Ok(value)
    }

    fn parse_primary(
        &mut self,
        language: &str,
        architecture: &str,
        os_version: &str,
    ) -> Result<bool> {
        match self.advance() {
            Some(Token::LParen) => {
                let value = self.parse_or(language, architecture, os_version)?;
                if !matches!(self.advance(), Some(Token::RParen)) {
                    return Err(AdobeError::InvalidCondition(format!(
                        "条件表达式缺少右括号: {}",
                        self.condition
                    )));
                }
                Ok(value)
            }
            Some(Token::Var(name)) => {
                let lhs = self.value_of(&name, language, architecture, os_version)?;
                self.parse_compare(&lhs)
            }
            Some(Token::Lit(value)) => self.parse_compare(&value),
            _ => Err(AdobeError::InvalidCondition(format!(
                "条件表达式语法错误: {}",
                self.condition
            ))),
        }
    }

    fn parse_compare(&mut self, lhs: &str) -> Result<bool> {
        let operator = self.advance();
        let token = self.advance();
        let check_rhs = |token: Option<Token>| -> Result<String> {
            let token = token.ok_or_else(|| {
                AdobeError::InvalidCondition(format!("条件表达式缺少比较值: {}", self.condition))
            })?;
            match token {
                Token::Var(name) => Err(AdobeError::InvalidCondition(format!(
                    "条件表达式右侧不能是变量 [{name}]: {}",
                    self.condition
                ))),
                Token::Lit(value) => Ok(value),
                _ => Err(AdobeError::InvalidCondition(format!(
                    "条件表达式比较值无效: {}",
                    self.condition
                ))),
            }
        };
        let version_op = match operator {
            Some(Token::Eq) => return Ok(lhs == check_rhs(token)?),
            Some(Token::Ne) => return Ok(lhs != check_rhs(token)?),
            Some(Token::Ge) => VersionOp::Ge,
            Some(Token::Gt) => VersionOp::Gt,
            Some(Token::Le) => VersionOp::Le,
            Some(Token::Lt) => VersionOp::Lt,
            _ => {
                return Err(AdobeError::InvalidCondition(format!(
                    "条件表达式缺少比较运算符: {}",
                    self.condition
                )));
            }
        };
        let rhs = check_rhs(token)?;
        let ordering = version_compare::compare(lhs, &rhs)
            .map_err(|()| AdobeError::InvalidCondition(format!("无法比较版本: {lhs} 和 {rhs}")))?;
        Ok(match version_op {
            VersionOp::Ge => matches!(ordering, Cmp::Gt | Cmp::Eq),
            VersionOp::Gt => ordering == Cmp::Gt,
            VersionOp::Le => matches!(ordering, Cmp::Lt | Cmp::Eq),
            VersionOp::Lt => ordering == Cmp::Lt,
        })
    }

    fn value_of(
        &self,
        name: &str,
        language: &str,
        architecture: &str,
        os_version: &str,
    ) -> Result<String> {
        match name {
            "installLanguage" => Ok(language.to_owned()),
            "OSArchitecture" => Ok(architecture.to_owned()),
            "OSVersion" => Ok(os_version.to_owned()),
            _ => Err(AdobeError::InvalidCondition(format!(
                "条件表达式包含未知变量 [{name}]: {}",
                self.condition
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CORE_LANGUAGE: &str = "[installLanguage]==ja_JP||[installLanguage]==ko_KR||[installLanguage]==zh_CN||[installLanguage]==zh_TW||[installLanguage]==en_US||[installLanguage]==fr_CA";

    #[test]
    fn evaluates_real_language_set_condition() {
        assert!(matches(CORE_LANGUAGE, "zh_CN", "arm64", "14.0").unwrap());
        assert!(matches(CORE_LANGUAGE, "fr_CA", "x64", "14.0").unwrap());
        assert!(!matches(CORE_LANGUAGE, "de_DE", "arm64", "14.0").unwrap());
    }

    #[test]
    fn evaluates_architecture_condition() {
        assert!(matches("[OSArchitecture]==arm64", "en_US", "arm64", "14.0").unwrap());
        assert!(!matches("[OSArchitecture]==arm64", "en_US", "x64", "14.0").unwrap());
        assert!(matches("[OSArchitecture]!=arm64", "en_US", "x64", "14.0").unwrap());
    }

    #[test]
    fn evaluates_composite_expression_with_parentheses() {
        let condition =
            "([installLanguage]==en_US||[installLanguage]==en_GB)&&[OSArchitecture]==arm64";
        assert!(matches(condition, "en_US", "arm64", "14.0").unwrap());
        assert!(!matches(condition, "en_US", "x64", "14.0").unwrap());
        assert!(!matches(condition, "de_DE", "arm64", "14.0").unwrap());
    }

    #[test]
    fn empty_condition_matches() {
        assert!(matches("", "en_US", "arm64", "14.0").unwrap());
        assert!(matches("   ", "en_US", "arm64", "14.0").unwrap());
    }

    #[test]
    fn rejects_unknown_variable() {
        matches("[installLang]==en_US", "en_US", "arm64", "14.0").unwrap_err();
        matches("[osarchitecture]==arm64", "en_US", "arm64", "14.0").unwrap_err();
    }

    #[test]
    fn rejects_invalid_syntax() {
        matches("[installLanguage]==", "en_US", "arm64", "14.0").unwrap_err();
        matches("==en_US", "en_US", "arm64", "14.0").unwrap_err();
        matches("[installLanguage]", "en_US", "arm64", "14.0").unwrap_err();
        matches("[installLanguage]==en_US&&", "en_US", "arm64", "14.0").unwrap_err();
        matches("(a==b", "en_US", "arm64", "14.0").unwrap_err();
        matches("[installLanguage]==en_US en_US", "en_US", "arm64", "14.0").unwrap_err();
    }

    #[test]
    fn evaluates_os_version_comparisons() {
        for (condition, version, expected) in [
            ("[OSVersion]>=14.0", "14.0", true),
            ("[OSVersion]>=14.0", "13.9", false),
            ("[OSVersion]>14.0", "14.0", false),
            ("[OSVersion]>14.0", "14.1", true),
            ("[OSVersion]<=14.0", "14.0", true),
            ("[OSVersion]<=14.0", "14.1", false),
            ("[OSVersion]<14.0", "14.0", false),
            ("[OSVersion]<14.0", "13.9", true),
            ("[OSVersion]==14.0", "14.0.0", false),
            ("[OSVersion]!=14.0", "14.0.0", true),
            (
                "([OSVersion]>=14.0&&[OSArchitecture]==arm64)||[installLanguage]==ja_JP",
                "14.2",
                true,
            ),
        ] {
            assert_eq!(
                matches(condition, "en_US", "arm64", version).unwrap(),
                expected,
                "{condition} with {version}"
            );
        }
    }

    #[test]
    fn rejects_invalid_version_comparisons() {
        for condition in [
            "[OSVersion]>=",
            "[OSVersion]=>14.0",
            "[OSVersion]><14.0",
            "[OSVersion]>=invalid",
        ] {
            assert!(
                matches(condition, "en_US", "arm64", "14.0").is_err(),
                "{condition}"
            );
        }
        matches("[OSVersion]>=14.0", "en_US", "arm64", "invalid").unwrap_err();
    }
}
