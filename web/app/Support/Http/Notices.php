<?php

declare(strict_types=1);

namespace App\Support\Http;

use App\Auth\Text;
use App\Http\Middleware\StartSession;
use Illuminate\Http\Request;
use InvalidArgumentException;
use Symfony\Component\HttpFoundation\Cookie;
use Symfony\Component\HttpFoundation\Response;

final class Notices
{
    public const COOKIE = 'doxland_notice';

    public const MAX_AGE = 120;

    public const CODES = [
        'report_filed' => ['ok', 'public.report.filed'],
        'report_duplicate' => ['info', 'public.report.duplicate'],
        'collection_report_filed' => ['ok', 'public.report.collection.filed'],
        'delete_done' => ['ok', 'public.delete.done'],
        'photo_report_filed' => ['ok', 'public.report.filed'],
        'crew_report_filed' => ['ok', 'public.report.filed'],
        'paste_created' => ['ok', 'public.new.created'],
    ];

    public const QUEUED = 'doxland.notice_cookie';

    public static function flash(Request $request, string $code): void
    {
        $notice = self::CODES[$code] ?? throw new InvalidArgumentException('Unknown notice.');
        if (StartSession::isEphemeral($request)) {
            $request->attributes->set(self::QUEUED, $code);

            return;
        }
        $request->session()->flash('notice', ['type' => $notice[0], 'text' => Text::get($notice[1])]);
    }

    /** @return array{type: string, text: string}|null */
    public static function read(Request $request): ?array
    {
        $code = $request->cookies->get(self::COOKIE);
        if (! is_string($code) || ! array_key_exists($code, self::CODES)) {
            return null;
        }
        [$type, $key] = self::CODES[$code];

        return ['type' => $type, 'text' => Text::get($key)];
    }

    public static function attach(Request $request, Response $response, bool $secure): void
    {
        $code = $request->attributes->get(self::QUEUED);
        if (is_string($code) && array_key_exists($code, self::CODES)) {
            $response->headers->setCookie(self::cookie($code, self::MAX_AGE, $secure));

            return;
        }
        if ($request->cookies->has(self::COOKIE)) {
            $response->headers->setCookie(self::cookie('', 0, $secure));
        }
    }

    private static function cookie(string $value, int $maxAge, bool $secure): Cookie
    {
        return new Cookie(self::COOKIE, $value, $maxAge === 0 ? 1 : time() + $maxAge, '/', null, $secure, true, false, Cookie::SAMESITE_LAX);
    }
}
