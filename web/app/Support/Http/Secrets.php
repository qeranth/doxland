<?php

declare(strict_types=1);

namespace App\Support\Http;

use App\Support\Nav\Nav;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use InvalidArgumentException;
use Symfony\Component\HttpFoundation\Response;

final class Secrets
{
    public const ATTRIBUTE = 'doxland.carries_secret';

    public const HEADER = 'X-Doxland-Compress';

    public const KINDS = ['delete_token', 'api_key', 'totp', 'recovery_codes', 'vault_wrap', 'review_token', 'dm_evidence', 'upload_token', 'live_token', 'identity', 'link_token'];

    public const ROUTES = [
        'paste.token',
        'account.2fa',
        'account.2fa.enable',
        'account.2fa.qr',
        'account.2fa.confirm',
        'account.2fa.recovery',
        'account.api_keys',
        'account.api_keys.store',
        'account.password',
        'uploads.start',
        'j.dm.live',
    ];

    public static function carry(Request $request, string $kind): void
    {
        if (! in_array($kind, self::KINDS, true)) {
            throw new InvalidArgumentException('Unknown secret kind.');
        }
        $request->attributes->set(self::ATTRIBUTE, $kind);
        Nav::classify($request, 'secret');
    }

    public static function carried(Request $request, Response $response): bool
    {
        if ($request->attributes->has(self::ATTRIBUTE) || $response->headers->get(self::HEADER) === 'no') {
            return true;
        }
        $route = $request->route();

        return $route instanceof Route && in_array($route->getName(), self::ROUTES, true);
    }
}
