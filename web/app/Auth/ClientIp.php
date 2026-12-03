<?php

declare(strict_types=1);

namespace App\Auth;

use App\Seal\Tags;
use Illuminate\Http\Request;
use InvalidArgumentException;

final class ClientIp
{
    public const CONSOLE = '127.0.0.1';

    public static function hash(Request $request): string
    {
        $ip = $request->ip();
        if (! is_string($ip)) {
            throw new InvalidArgumentException('The request has no client address.');
        }

        return self::hashOf($ip);
    }

    public static function hashOf(string $ip): string
    {
        return app(Tags::class)->ipHex($ip);
    }
}
