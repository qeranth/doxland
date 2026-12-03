<?php

declare(strict_types=1);

namespace App\Support\Http;

use App\Core\CoreImage;
use App\Http\Middleware\SecurityHeaders;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class Images
{
    public const NO_COOKIES = 'doxland.no_cookies';

    public const POLICY = "default-src 'none'; sandbox";

    public static function respond(Request $request, CoreImage $image): Response
    {
        $request->attributes->set(self::NO_COOKIES, true);
        $request->attributes->set(SecurityHeaders::OWN_CACHE_CONTROL, true);

        return response($image->bytes, 200, [
            'Content-Type' => (string) $image->type,
            'Content-Length' => (string) mb_strlen($image->bytes, '8bit'),
            'Cache-Control' => 'private, no-store',
            'Content-Security-Policy' => self::POLICY,
            'Cross-Origin-Resource-Policy' => 'same-origin',
            'Content-Disposition' => 'inline',
        ]);
    }
}
