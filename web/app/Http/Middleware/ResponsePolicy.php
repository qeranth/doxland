<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Http\Conditional;
use App\Support\Http\Images;
use App\Support\Http\Secrets;
use App\Support\Metrics;
use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;
use Closure;
use Illuminate\Auth\AuthManager;
use Illuminate\Foundation\Vite;
use Illuminate\Http\Request;
use Illuminate\Http\Response as HttpResponse;
use Symfony\Component\HttpFoundation\BinaryFileResponse;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\HttpFoundation\StreamedResponse;

final readonly class ResponsePolicy
{
    public const GUEST_CACHE_CONTROL = 'private, no-cache';

    public const MAX_TAGGED_BYTES = 2_097_152;

    public const ENVELOPE_PREFIX = 'f1-';

    public function __construct(
        private Metrics $metrics,
        private Vite $vite,
        private AuthManager $auth,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $response = $next($request);
        if ($request->attributes->get(Images::NO_COOKIES) === true) {
            foreach ($response->headers->getCookies() as $cookie) {
                $response->headers->removeCookie($cookie->getName(), $cookie->getPath(), $cookie->getDomain());
            }
            $response->headers->remove('Set-Cookie');
        }
        $type = mb_strtolower((string) $response->headers->get('Content-Type', ''));
        $textual = str_starts_with($type, 'text/html') || str_starts_with($type, 'application/json');
        if (Secrets::carried($request, $response)) {
            $response->headers->set(Secrets::HEADER, 'no');
            $response->headers->remove('ETag');
            $response->headers->set('Cache-Control', 'no-store, private');
            $request->attributes->set(SecurityHeaders::OWN_CACHE_CONTROL, true);
            $this->metrics->increment('doxland_web_compressed_total', ['outcome' => 'secret']);

            return $response;
        }
        $response->headers->remove(Secrets::HEADER);
        if ($textual) {
            $this->metrics->increment('doxland_web_compressed_total', ['outcome' => 'compressible']);
        }
        $envelope = str_starts_with($type, Nav::TYPE);
        if (! $this->taggable($request, $response, $type, $envelope)) {
            return $response;
        }
        $cacheControl = $envelope ? (string) $response->headers->get('Cache-Control') : self::GUEST_CACHE_CONTROL;
        $etag = 'W/"'.($envelope ? self::ENVELOPE_PREFIX : '').mb_substr($this->digest($request, $response, $envelope), 0, 32, '8bit').'"';
        $request->attributes->set(SecurityHeaders::OWN_CACHE_CONTROL, true);
        if (Conditional::noneMatch($request->headers->get('If-None-Match'), mb_substr($etag, 3, -1, '8bit'))) {
            $this->metrics->increment('doxland_web_etag_total', ['result' => $envelope ? 'envelope_not_modified' : 'not_modified']);

            return new HttpResponse('', 304, [
                'ETag' => $etag,
                'Cache-Control' => $cacheControl,
                'Vary' => Nav::VARY,
            ]);
        }
        $this->metrics->increment('doxland_web_etag_total', ['result' => $envelope ? 'envelope_sent' : 'sent']);
        $response->headers->set('ETag', $etag);
        $response->headers->set('Cache-Control', $cacheControl);

        return $response;
    }

    private function taggable(Request $request, Response $response, string $type, bool $envelope): bool
    {
        if ($envelope && ! $response->headers->hasCacheControlDirective('public')) {
            return false;
        }
        if ($response->getStatusCode() !== 200 || ! ($request->isMethod('GET') || $request->isMethod('HEAD'))
            || ! ($envelope || str_starts_with($type, 'text/html')) || $response instanceof StreamedResponse || $response instanceof BinaryFileResponse
            || $response->headers->getCookies() !== [] || $response->headers->has('Set-Cookie')
            || $request->attributes->get(MaskTokens::ONE_TIME) === true || $request->attributes->get(SecurityHeaders::RESPONSE_CLASS) !== null) {
            return false;
        }
        if (! (StartSession::isGuest($request) || $request->attributes->get(PageCache::SERVED) === true) || ($this->auth->hasResolvedGuards() && $this->auth->guard()->check())) {
            return false;
        }
        $body = $response->getContent();

        return is_string($body) && $body !== '' && mb_strlen($body, '8bit') <= ($envelope ? Envelope::MAX_BYTES : self::MAX_TAGGED_BYTES);
    }

    private function digest(Request $request, Response $response, bool $envelope): string
    {
        $source = $request->attributes->get(MaskTokens::ETAG_SOURCE);
        if (! is_string($source)) {
            $body = (string) $response->getContent();
            $nonce = $this->vite->cspNonce();
            $source = hash('sha256', is_string($nonce) && $nonce !== '' ? str_replace($nonce, PageCache::PLACEHOLDER, $body) : $body);
        }
        $scope = $envelope ? "\0nav".Nav::VERSION."\0".$request->getPathInfo() : '';

        return rtrim(strtr(base64_encode(hash('sha256', $source."\0".(string) $response->headers->get('Content-Language', '').$scope, true)), '+/', '-_'), '=');
    }
}
