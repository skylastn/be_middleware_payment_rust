//! `PaymentMethodView`: a method with the rows its resource serializes.

use crate::models::{PaymentCategory, PaymentGateway, PaymentMethod};

/// A payment method with the rows its resource serializes.
#[derive(Debug, Clone)]
pub struct PaymentMethodView {
    pub method: PaymentMethod,
    pub category: Option<PaymentCategory>,
    pub gateway: Option<PaymentGateway>,
}
