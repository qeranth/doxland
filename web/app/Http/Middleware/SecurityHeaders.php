<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Nav\Nav;
use App\Support\Onion;
use Closure;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Foundation\Vite;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class SecurityHeaders
{
    public const PERMISSIONS_POLICY = 'accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=(), browsing-topics=()';

    public const PLAIN_POLICY = "default-src 'none'; frame-ancestors 'none'";

    public const FEED_POLICY = "default-src 'none'; frame-ancestors 'none'; sandbox";

    public const EMBED_POLICY = "default-src 'none'; style-src 'self'; img-src 'none'; script-src 'none'; form-action 'none'; "
        ."base-uri 'none'; object-src 'none'; frame-ancestors *";

    public const OWN_CACHE_CONTROL = 'doxland.own_cache_control';

    public const LAST_MODIFIED = 'doxland.last_modified';

    public const CRYPTO_WORKER = 'doxland.crypto_worker';

    public const BLOB_IMAGES = 'doxland.blob_images';

    public const RESPONSE_CLASS = 'doxland.response_class';

    public const CLASS_EMBED = 'embed';

    public const CLASS_FEED = 'feed';

    public function __construct(
        private readonly Application $app,
        private readonly Vite $vite,
    ) {}

    public static function htmlPolicy(string $nonce, bool $upgrade, bool $cryptoWorker = false, bool $blobImages = false): string
    {
        $script = "script-src 'nonce-".$nonce."' 'strict-dynamic'".($cryptoWorker ? " 'wasm-unsafe-eval'" : '');
        $worker = $cryptoWorker ? "worker-src 'self' blob:" : "worker-src 'self'";
        $images = $blobImages ? "img-src 'self' blob:" : "img-src 'self'";
        $policy = "default-src 'none'; ".$script."; style-src 'self'; font-src 'self'; ".$images.'; '
            ."connect-src 'self'; ".$worker."; form-action 'self'; frame-ancestors 'none'; base-uri 'none'; "
            ."object-src 'none'; manifest-src 'self'; require-trusted-types-for 'script'; trusted-types doxland";

        return $upgrade ? $policy.'; upgrade-insecure-requests' : $policy;
    }

    public static function shellPolicy(string $nonce, bool $upgrade): string
    {
        $policy = "default-src 'none'; script-src 'nonce-".$nonce."' 'strict-dynamic' 'wasm-unsafe-eval'; style-src 'self'; font-src 'self'; img-src 'self' blob:; "
            ."connect-src 'self'; worker-src 'self' blob:; form-action 'self'; frame-ancestors 'none'; base-uri 'none'; "
            ."object-src 'none'; manifest-src 'self'; require-trusted-types-for 'script'; trusted-types doxland doxland-nav";

        return $upgrade ? $policy.'; upgrade-insecure-requests' : $policy;
    }

    public static function inShell(Request $request): bool
    {
        $name = Nav::routeName($request);

        return ($name === null || ! str_starts_with($name, 'admin.')) && $request->attributes->get(self::RESPONSE_CLASS) === null;
    }

    public static function embedPolicy(bool $upgrade): string
    {
        return $upgrade ? self::EMBED_POLICY.'; upgrade-insecure-requests' : self::EMBED_POLICY;
    }

    public static function allowCryptoWorker(Request $request): void
    {
        $request->attributes->set(self::CRYPTO_WORKER, true);
    }

    public static function allowBlobImages(Request $request): void
    {
        $request->attributes->set(self::BLOB_IMAGES, true);
    }

    public static function markClass(Request $request, string $class): void
    {
        if ($class === self::CLASS_EMBED || $class === self::CLASS_FEED) {
            $request->attributes->set(self::RESPONSE_CLASS, $class);
            $request->attributes->set(self::OWN_CACHE_CONTROL, true);
        }
    }

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $nonce = base64_encode(random_bytes(16));
        $this->vite->useCspNonce($nonce);

        $response = $next($request);
        $headers = $response->headers;
        $secure = $this->app->environment('production') && ! Onion::via($request);
        $class = $request->attributes->get(self::RESPONSE_CLASS);

        $notModified = $response->getStatusCode() === 304;
        $type = mb_strtolower((string) $headers->get('Content-Type', $notModified ? '' : 'text/html'));
        if ($type === 'text/html; charset=utf-8') {
            $headers->set('Content-Type', 'text/html; charset=UTF-8');
        }
        if ($notModified) {
            $headers->remove('Content-Security-Policy');
            $headers->set('X-Frame-Options', 'DENY');
            $headers->set('Cross-Origin-Resource-Policy', 'same-origin');
        } elseif ($class === self::CLASS_EMBED) {
            $headers->set('Content-Security-Policy', self::embedPolicy($secure));
            $headers->remove('X-Frame-Options');
            $headers->set('Cross-Origin-Resource-Policy', 'cross-origin');
            $headers->set('X-Robots-Tag', 'noindex');
        } elseif ($class === self::CLASS_FEED) {
            $headers->set('Content-Security-Policy', self::FEED_POLICY);
            $headers->set('X-Frame-Options', 'DENY');
            $headers->set('Cross-Origin-Resource-Policy', 'same-origin');
        } else {
            if (! $headers->has('Content-Security-Policy')) {
                $headers->set('Content-Security-Policy', match (true) {
                    ! str_starts_with($type, 'text/html') => self::PLAIN_POLICY,
                    self::inShell($request) => self::shellPolicy($nonce, $secure),
                    default => self::htmlPolicy($nonce, $secure, $request->attributes->get(self::CRYPTO_WORKER) === true, $request->attributes->get(self::BLOB_IMAGES) === true),
                });
            }
            $headers->set('X-Frame-Options', 'DENY');
            $headers->set('Cross-Origin-Resource-Policy', 'same-origin');
        }
        $headers->set('X-Content-Type-Options', 'nosniff');
        $headers->set('Referrer-Policy', 'no-referrer');
        $headers->set('Cross-Origin-Opener-Policy', 'same-origin');
        $headers->set('Permissions-Policy', self::PERMISSIONS_POLICY);
        if ($request->attributes->get(self::OWN_CACHE_CONTROL) !== true || ! $headers->has('Cache-Control')) {
            $headers->set('Cache-Control', 'no-store, private');
        }
        $lastModified = $request->attributes->get(self::LAST_MODIFIED);
        if ($response->getStatusCode() === 304 && is_string($lastModified) && preg_match('/\A[A-Z][a-z]{2}, [0-9]{2} [A-Z][a-z]{2} [0-9]{4} [0-9]{2}:[0-9]{2}:[0-9]{2} GMT\z/', $lastModified) === 1) {
            $headers->set('Last-Modified', $lastModified);
        }
        $headers->remove('X-Powered-By');
        $headers->remove('Server');
        if ($secure) {
            $headers->set('Strict-Transport-Security', 'max-age=63072000; includeSubDomains; preload');
        }

        return $response;
    }
}
