//! Stripe payment method types (`App\Enums\StripePaymentMethodType`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StripePaymentMethodType {
    Card,
    Fpx,
    Grabpay,
    Link,
    Alipay,
    Bancontact,
    Eps,
    Giropay,
    Ideal,
    P24,
    Paynow,
    SepaDebit,
    Sofort,
    WechatPay,
}

impl StripePaymentMethodType {
    pub const ALL: [Self; 14] = [
        Self::Card,
        Self::Fpx,
        Self::Grabpay,
        Self::Link,
        Self::Alipay,
        Self::Bancontact,
        Self::Eps,
        Self::Giropay,
        Self::Ideal,
        Self::P24,
        Self::Paynow,
        Self::SepaDebit,
        Self::Sofort,
        Self::WechatPay,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Fpx => "fpx",
            Self::Grabpay => "grabpay",
            Self::Link => "link",
            Self::Alipay => "alipay",
            Self::Bancontact => "bancontact",
            Self::Eps => "eps",
            Self::Giropay => "giropay",
            Self::Ideal => "ideal",
            Self::P24 => "p24",
            Self::Paynow => "paynow",
            Self::SepaDebit => "sepa_debit",
            Self::Sofort => "sofort",
            Self::WechatPay => "wechat_pay",
        }
    }

    pub fn values() -> Vec<&'static str> {
        Self::ALL.iter().map(|method| method.as_str()).collect()
    }

    /// Parse a method type or its `_stripe` suffixed alias.
    pub fn from_name(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "card_stripe" => Some(Self::Card),
            "fpx_stripe" => Some(Self::Fpx),
            "grabpay_stripe" => Some(Self::Grabpay),
            "link_stripe" => Some(Self::Link),
            "alipay_stripe" => Some(Self::Alipay),
            "bancontact_stripe" => Some(Self::Bancontact),
            "eps_stripe" => Some(Self::Eps),
            "giropay_stripe" => Some(Self::Giropay),
            "ideal_stripe" => Some(Self::Ideal),
            "p24_stripe" => Some(Self::P24),
            "paynow_stripe" => Some(Self::Paynow),
            "sepa_debit_stripe" | "sepa_stripe" => Some(Self::SepaDebit),
            "sofort_stripe" => Some(Self::Sofort),
            "wechat_pay_stripe" | "wechat_stripe" => Some(Self::WechatPay),
            other => Self::ALL
                .into_iter()
                .find(|method| method.as_str() == other),
        }
    }

    /// Method types shown on hosted checkout when the request pins none.
    pub fn default_checkout_values() -> Vec<&'static str> {
        vec![
            Self::Card.as_str(),
            Self::Fpx.as_str(),
            Self::Grabpay.as_str(),
            Self::Link.as_str(),
        ]
    }
}
