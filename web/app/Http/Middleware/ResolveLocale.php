<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\I18n\Locales;
use Closure;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Http\Request;
use Symfony\Component\HttpFoundation\Response;

final class ResolveLocale
{
    public const SOURCE = 'doxland.locale_source';

    public const SOURCE_COOKIE = 'cookie';

    public const SOURCE_HEADER = 'header';

    public const SOURCE_DEFAULT = 'default';

    public function __construct(
        private readonly Application $app,
        private readonly Config $config,
        private readonly Locales $locales,
    ) {}

    /** @return non-empty-string */
    public static function cookieName(bool $secure): string
    {
        return $secure ? '__Host-doxland_locale' : 'doxland_locale';
    }

    public const COOKIELESS = [
        '#\A/p/[0-9A-Za-z]{12}/embed\z#',
        '#\A/feed/recent\.atom\z#',
        '#\A/u/[a-z0-9_]{3,24}/feed\.atom\z#',
        '#\A/c/[0-9A-Za-z]{12}/feed\.atom\z#',
    ];

    public static function cookieless(Request $request): bool
    {
        $path = $request->getPathInfo();
        foreach (self::COOKIELESS as $pattern) {
            if (preg_match($pattern, $path) === 1) {
                return true;
            }
        }

        return false;
    }

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $cookieless = self::cookieless($request);
        $cookie = $cookieless ? null : $request->cookies->get(self::cookieName((bool) $this->config->get('session.secure')));
        $chosen = $this->locales->find($cookie);
        $source = self::SOURCE_COOKIE;
        if ($chosen === null) {
            $chosen = $this->locales->negotiate($request->headers->get('Accept-Language'));
            $source = $chosen === null ? self::SOURCE_DEFAULT : self::SOURCE_HEADER;
        }
        $locale = $chosen ?? $this->locales->fallback();
        $request->attributes->set(self::SOURCE, $source);
        $this->app->setLocale($locale->code);

        $response = $next($request);
        self::vary($response, ! $cookieless);
        $response->headers->set('Content-Language', $this->locales->get($this->app->getLocale())->lang);

        return $response;
    }

    public static function vary(Response $response, bool $cookie = true): void
    {
        $tokens = [];
        $seen = [];
        $base = $cookie ? ['Accept-Language', 'Cookie'] : ['Accept-Language'];
        foreach ([...array_filter($response->getVary(), is_string(...)), ...$base] as $value) {
            foreach (explode(',', $value) as $token) {
                $token = trim($token);
                $folded = mb_strtolower($token);
                if ($token !== '' && ! isset($seen[$folded])) {
                    $seen[$folded] = true;
                    $tokens[] = $token;
                }
            }
        }
        $response->setVary($tokens);
    }
}
