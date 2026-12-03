<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Support\Onion;
use Closure;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Http\Request;
use Illuminate\Routing\UrlGenerator;
use Symfony\Component\HttpFoundation\IpUtils;
use Symfony\Component\HttpFoundation\Response;

final readonly class OnionOrigin
{
    public const PROXIES = ['127.0.0.1'];

    public function __construct(
        private Config $config,
        private UrlGenerator $urls,
    ) {}

    /** @param Closure(Request): Response $next */
    public function handle(Request $request, Closure $next): Response
    {
        $host = Onion::host();
        $peer = $request->server->get('REMOTE_ADDR');
        $trusted = is_string($peer) && IpUtils::checkIp($peer, self::PROXIES);
        $named = $trusted && $host !== null && self::single($request, 'X-Forwarded-Host', static fn (string $value): bool => self::bare($value) === $host);
        $circuit = $trusted && self::single($request, 'X-Forwarded-For', Onion::isCircuit(...));
        if ($named !== $circuit) {
            return response("bad request\n", 400, ['Content-Type' => 'text/plain; charset=utf-8']);
        }
        if ($named && $host !== null) {
            $origin = 'http://'.$host;
            $this->config->set([
                'app.url' => $origin,
                'session.secure' => false,
                'session.cookie' => Onion::SESSION_COOKIE,
            ]);
            $this->urls->forceRootUrl($origin);
            $this->urls->forceScheme('http');
            $request->attributes->set(Onion::ATTRIBUTE, Onion::ORIGIN);
        }

        return $next($request);
    }

    /** @param Closure(string): bool $accept */
    private static function single(Request $request, string $name, Closure $accept): bool
    {
        $values = $request->headers->all($name);

        return count($values) === 1 && is_string($values[0]) && ! str_contains($values[0], ',') && $accept($values[0]);
    }

    private static function bare(string $host): string
    {
        $host = mb_strtolower($host);

        return str_ends_with($host, ':80') ? mb_substr($host, 0, -3) : $host;
    }
}
