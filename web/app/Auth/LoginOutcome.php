<?php

declare(strict_types=1);

namespace App\Auth;

enum LoginOutcome: string
{
    case Success = 'success';
    case BadCredentials = 'bad_credentials';
    case Banned = 'banned';
    case Throttled = 'throttled';
    case TotpRequired = 'totp_required';
    case TotpFailed = 'totp_failed';
    case TotpSuccess = 'totp_success';
    case PasskeySuccess = 'passkey_success';
    case PasskeyFailed = 'passkey_failed';
    case PasskeySuspended = 'passkey_suspended';
    case SecondFactorPasskey = 'second_factor_passkey';
    case LegacyRequired = 'legacy_required';
}
