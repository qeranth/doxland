<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\CsrfTokens;
use App\Support\MaskedTokens;
use App\Support\Metrics;
use Closure;
use Illuminate\Contracts\Encryption\Encrypter;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Illuminate\Session\TokenMismatchException;
use Symfony\Component\HttpFoundation\Response;

final class VerifyCsrfToken extends PreventRequestForgery
{
    public const HEADER = 'X-CSRF-TOKEN';

    protected $addHttpCookie = false;

    public function __construct(
        Application $app,
        Encrypter $encrypter,
        private readonly Metrics $metrics,
        private readonly CsrfTokens $csrf,
    ) {
        parent::__construct($app, $encrypter);
    }

    public static function origin(string $url): ?string
    {
        $parts = parse_url($url);
        if (! is_array($parts) || ! isset($parts['scheme'], $parts['host'])) {
            return null;
        }
        $scheme = mb_strtolower($parts['scheme']);
        $origin = $scheme.'://'.mb_strtolower($parts['host']);
        $port = $parts['port'] ?? null;
        if ($port !== null && ! ($scheme === 'http' && $port === 80) && ! ($scheme === 'https' && $port === 443)) {
            $origin .= ':'.$port;
        }

        return $origin;
    }

    /**
     * @param  Request  $request
     * @param  Closure(Request): Response  $next
     */
    public function handle($request, Closure $next): Response
    {
        if ($this->isReading($request) || $this->runningUnitTests() || $this->inExceptArray($request)) {
            return $next($request);
        }
        if ($this->passes($request)) {
            return $next($request);
        }
        $this->metrics->increment('doxland_web_csrf_failures_total');

        throw new TokenMismatchException('CSRF token mismatch.');
    }

    public function passes(Request $request): bool
    {
        $stateless = StartSession::isEphemeral($request) || StartSession::isFresh($request);

        return $this->fromOwnOrigin($request, $stateless) && ($stateless ? $this->statelessMatch($request) : $this->tokensMatch($request));
    }

    /** @param Request $request */
    protected function tokensMatch($request): bool
    {
        $expected = $request->session()->token();

        return is_string($expected) && $expected !== '' && MaskedTokens::matches(self::presented($request), $expected);
    }

    private function statelessMatch(Request $request): bool
    {
        $field = $request->request->get('_token');
        if (is_string($field)) {
            $route = $request->route();
            $name = $route instanceof Route ? $route->getName() : null;
            $raw = MaskedTokens::unmask($field);

            return is_string($name) && $raw !== null && $this->csrf->valid($raw, $name);
        }
        $raw = MaskedTokens::unmask($request->headers->get(self::HEADER));

        return $raw !== null && $this->csrf->valid($raw, CsrfTokens::CLIENT);
    }

    private static function presented(Request $request): mixed
    {
        $token = $request->request->get('_token');

        return is_string($token) ? $token : $request->headers->get(self::HEADER);
    }

    private function fromOwnOrigin(Request $request, bool $strict): bool
    {
        $site = $request->headers->get('Sec-Fetch-Site');
        if ($site !== null && $site !== 'same-origin') {
            return false;
        }
        $origin = $request->headers->get('Origin');
        if ($origin === null) {
            return ! $strict || $site === 'same-origin';
        }
        if ($origin === 'null') {
            return $site === 'same-origin';
        }
        $expected = self::origin(config()->string('app.url'));

        return $expected !== null && hash_equals($expected, mb_strtolower($origin));
    }
}
