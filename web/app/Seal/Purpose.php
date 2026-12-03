<?php

declare(strict_types=1);

namespace App\Seal;

use App\Keyd\Domain;
use App\Keyd\Purpose as KeyPurpose;

enum Purpose: int
{
    case TotpSecret = 0x2001;
    case BanReason = 0x2002;
    case PasskeyName = 0x2003;
    case SessionSummary = 0x2004;
    case VaultWrap = 0x2005;
    case AdminAuditDetails = 0x2101;
    case Session = 0x2201;
    case Cache = 0x2202;

    public function label(): string
    {
        return match ($this) {
            self::TotpSecret => 'totp_secret',
            self::BanReason => 'ban_reason',
            self::PasskeyName => 'passkey_name',
            self::SessionSummary => 'session_summary',
            self::VaultWrap => 'vault_wrap',
            self::AdminAuditDetails => 'admin_audit_details',
            self::Session => 'web_session',
            self::Cache => 'web_cache',
        };
    }

    public function table(): string
    {
        return match ($this) {
            self::TotpSecret => 'web.user_totp',
            self::BanReason, self::VaultWrap => 'web.users',
            self::PasskeyName => 'web.user_passkeys',
            self::SessionSummary => 'web.user_sessions',
            self::AdminAuditDetails => 'web.admin_audit',
            self::Session, self::Cache => 'valkey',
        };
    }

    public function column(): string
    {
        return match ($this) {
            self::TotpSecret => 'secret',
            self::BanReason => 'ban_reason',
            self::PasskeyName => 'name',
            self::SessionSummary => 'summary',
            self::VaultWrap => 'vault_wrap',
            self::AdminAuditDetails => 'details',
            self::Session => 'doxland:web:session',
            self::Cache => 'doxland:web:cache',
        };
    }

    public function padded(): bool
    {
        return ! in_array($this, [self::TotpSecret, self::VaultWrap], true);
    }

    public function isText(): bool
    {
        return in_array($this, [self::BanReason, self::PasskeyName, self::SessionSummary, self::AdminAuditDetails], true);
    }

    public function maxBytes(): int
    {
        return match ($this) {
            self::TotpSecret => 128,
            self::BanReason => 2000,
            self::PasskeyName => 256,
            self::SessionSummary => 512,
            self::VaultWrap => 65,
            self::AdminAuditDetails => 65_536,
            self::Session => 16_777_216,
            self::Cache => 2_113_536,
        };
    }

    public function domain(): ?Domain
    {
        return match ($this) {
            self::TotpSecret, self::BanReason, self::PasskeyName, self::SessionSummary, self::VaultWrap => Domain::User,
            self::AdminAuditDetails => Domain::Audit,
            self::Session, self::Cache => null,
        };
    }

    public function epochKey(): ?KeyPurpose
    {
        return match ($this) {
            self::Session => KeyPurpose::WebSession,
            self::Cache => KeyPurpose::WebCache,
            default => null,
        };
    }

    public function sealedLength(int $dataBytes): int
    {
        return Sealer::HEADER + Sealer::recordLength($this->padded(), $dataBytes) + Sealer::TAG;
    }
}
