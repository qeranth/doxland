<?php

declare(strict_types=1);

namespace App\Auth;

enum ThrottleRule: string
{
    case LoginIp = 'login-ip';
    case LoginUsername = 'login-username';
    case LoginFailures = 'login-failures';
    case TwoFactorLogin = 'login-2fa';
    case RegisterWithPow = 'register-pow';
    case RegisterWithoutPow = 'register-nopow';
    case Reauth = 'reauth';
    case PasswordChange = 'password-change';
    case PasskeyRegister = 'passkey-register';
    case BulkPreview = 'bulk-preview';
    case Checkout = 'checkout';
    case CheckoutIp = 'checkout-ip';
    case OrderStatus = 'order-status';
    case OrderClaim = 'order-claim';
    case TelegramLink = 'tg-link';
    case TelegramState = 'tg-state';
    case TelegramWidget = 'tg-widget';
    case ShowcaseBio = 'showcase-bio';
    case ShowcasePins = 'showcase-pins';
    case ShowcaseBanner = 'showcase-banner';
    case AdminMoney = 'admin-money';

    public function maxAttempts(): int
    {
        return match ($this) {
            self::LoginIp => 20,
            self::LoginUsername, self::LoginFailures => 10,
            self::TwoFactorLogin, self::RegisterWithPow, self::Reauth, self::PasswordChange => 5,
            self::RegisterWithoutPow => 2,
            self::PasskeyRegister => 10,
            self::BulkPreview, self::CheckoutIp, self::ShowcaseBio, self::ShowcasePins, self::ShowcaseBanner => 30,
            self::Checkout, self::OrderClaim, self::TelegramLink, self::TelegramWidget => 10,
            self::OrderStatus => 120,
            self::TelegramState, self::AdminMoney => 60,
        };
    }

    public function decaySeconds(): int
    {
        return match ($this) {
            self::LoginIp, self::LoginUsername, self::LoginFailures, self::Reauth => 900,
            self::TwoFactorLogin => 300,
            self::RegisterWithPow, self::RegisterWithoutPow, self::PasswordChange, self::PasskeyRegister, self::BulkPreview,
            self::Checkout, self::CheckoutIp, self::OrderClaim, self::TelegramLink, self::ShowcaseBio, self::ShowcasePins, self::ShowcaseBanner, self::AdminMoney => 3600,
            self::OrderStatus, self::TelegramState => 60,
            self::TelegramWidget => 600,
        };
    }
}
