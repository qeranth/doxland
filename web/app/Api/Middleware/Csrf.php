<?php

declare(strict_types=1);

namespace App\Api\Middleware;

use App\Api\ApiError;
use App\Http\Middleware\StartSession;
use App\Http\Middleware\VerifyCsrfToken;
use App\Support\CsrfTokens;
use App\Support\MaskedTokens;
use App\Support\Metrics;
use Closure;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final readonly class Csrf
{
    public const HEADER = 'X-CSRF-Token';

    public function __construct(
        private CsrfTokens $tokens,
        private Metrics $metrics,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        if ($request->isMethod('GET') || $request->isMethod('HEAD')) {
            return $next($request);
        }
        if (! $this->passes($request)) {
            $this->metrics->increment('doxland_web_csrf_failures_total');

            throw ApiError::forbidden('csrf_invalid');
        }

        return $next($request);
    }

    public function passes(Request $request): bool
    {
        if ($request->getContent() !== '' && ! Boundary::isJson($request)) {
            return false;
        }
        if (! self::sameOrigin($request)) {
            return false;
        }
        $presented = $request->headers->get(self::HEADER);
        if (! is_string($presented) || $presented === '' || mb_strlen($presented, '8bit') > 256) {
            return false;
        }
        if (StartSession::isEphemeral($request) || StartSession::isFresh($request)) {
            $raw = MaskedTokens::unmask($presented);

            return $raw !== null && $this->tokens->valid($raw, CsrfTokens::CLIENT);
        }
        $expected = $request->session()->token();

        return is_string($expected) && $expected !== '' && MaskedTokens::matches($presented, $expected);
    }

    public static function sameOrigin(Request $request): bool
    {
        $site = $request->headers->get('Sec-Fetch-Site');
        if ($site !== null && $site !== 'same-origin') {
            return false;
        }
        $origin = $request->headers->get('Origin');
        if ($origin === null) {
            return $site === 'same-origin';
        }
        $expected = VerifyCsrfToken::origin(config()->string('app.url'));

        return $expected !== null && hash_equals($expected, mb_strtolower($origin));
    }

    public function token(Request $request): string
    {
        if (StartSession::isEphemeral($request)) {
            return MaskedTokens::mask($this->tokens->issue(CsrfTokens::CLIENT));
        }
        $token = $request->session()->token();

        return is_string($token) && $token !== '' ? MaskedTokens::mask($token) : MaskedTokens::mask($this->tokens->issue(CsrfTokens::CLIENT));
    }
}
