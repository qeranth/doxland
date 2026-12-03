<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use App\Core\MisconfiguredService;
use App\Support\Onion;
use App\Support\SiteUrl;
use Illuminate\Support\Facades\Log;

final class RelyingParty
{
    public const NAME = 'doxland';

    private static bool $reported = false;

    public static function available(): bool
    {
        if (Onion::via(request())) {
            return false;
        }
        try {
            $literal = SiteUrl::hostIsIpLiteral();
        } catch (MisconfiguredService) {
            $literal = true;
        }
        if ($literal && ! self::$reported) {
            self::$reported = true;
            Log::warning('passkeys unavailable', ['event' => 'passkeys_unavailable']);
        }

        return ! $literal;
    }

    public static function id(): string
    {
        return SiteUrl::host();
    }

    public static function origin(): string
    {
        return SiteUrl::base();
    }

    public static function idHash(): string
    {
        return hash('sha256', self::id(), true);
    }
}
