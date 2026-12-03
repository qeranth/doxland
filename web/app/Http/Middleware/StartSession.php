<?php

declare(strict_types=1);

namespace App\Http\Middleware;

use App\Auth\Authenticator;
use App\Http\Controllers\Account\RegisterController;
use App\Support\Metrics;
use App\Support\Session\SealedSessionManager;
use App\Support\ValkeyHealth;
use Closure;
use Illuminate\Auth\AuthManager;
use Illuminate\Contracts\Cache\Factory as CacheFactory;
use Illuminate\Contracts\Config\Repository as Config;
use Illuminate\Contracts\Session\Session;
use Illuminate\Http\Request;
use Illuminate\Routing\Route;
use Illuminate\Session\Middleware\StartSession as BaseStartSession;
use Illuminate\Session\SessionManager;
use Illuminate\Support\Facades\Log;
use Predis\PredisException;
use Symfony\Component\HttpFoundation\Cookie;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\HttpKernel\Exception\HttpException;

final class StartSession extends BaseStartSession
{
    public const EPHEMERAL = 'doxland.session_ephemeral';

    public const FRESH = 'doxland.session_fresh';

    public const RETRY_AFTER = 5;

    public const STARTING_ROUTES = ['login.back', 'login.store', 'login.passkey', 'login.2fa.store', 'login.2fa.passkey', 'register', 'register.store', 'api.createSession'];

    public const KEEPS = [Authenticator::PENDING, RegisterController::PENDING_ID, 'url.intended'];

    private bool $ephemeral = false;

    private bool $dropping = false;

    private bool $hadCookie = false;

    public function __construct(
        SessionManager $manager,
        CacheFactory $cache,
        private readonly ValkeyHealth $valkey,
        private readonly Config $config,
        private readonly AuthManager $auth,
        private readonly Metrics $metrics,
    ) {
        parent::__construct($manager, static fn (): CacheFactory => $cache);
    }

    public static function unavailableResponse(): Response
    {
        $headers = ['Retry-After' => (string) self::RETRY_AFTER];

        return response()->view('errors.503', ['exception' => new HttpException(503, 'unavailable', null, $headers)], 503, $headers);
    }

    /**
     * @param  Request  $request
     * @param  Closure(Request): Response  $next
     */
    public function handle($request, Closure $next): Response
    {
        $reading = $request->isMethod('GET') || $request->isMethod('HEAD');
        $this->sealed()->endEphemeral();
        $this->hadCookie = $this->hasSessionCookie($request);
        if (! $this->valkey->available()) {
            if (! $reading) {
                return $this->refuse($request);
            }
            $this->degrade($request, 'valkey');
        } elseif (! $this->hadCookie && self::starts($request)) {
            $request->attributes->set(self::FRESH, true);
        } elseif (! $this->hadCookie && ! PageCache::signedIn($this->auth)) {
            $request->attributes->set(self::EPHEMERAL, 'guest');
        }
        $this->ephemeral = self::isEphemeral($request);
        try {
            $response = parent::handle($request, $next);
        } finally {
            $this->sealed()->endEphemeral();
        }

        return $response instanceof Response ? $response : self::unavailableResponse();
    }

    public static function isEphemeral(Request $request): bool
    {
        return $request->attributes->has(self::EPHEMERAL);
    }

    public static function isGuest(Request $request): bool
    {
        return $request->attributes->get(self::EPHEMERAL) === 'guest';
    }

    public static function isFresh(Request $request): bool
    {
        return $request->attributes->get(self::FRESH) === true;
    }

    public static function starts(Request $request): bool
    {
        $route = $request->route();

        return $route instanceof Route && in_array($route->getName(), self::STARTING_ROUTES, true);
    }

    /** @return Session */
    public function getSession(Request $request)
    {
        if (self::isEphemeral($request)) {
            return $this->arraySession();
        }

        return parent::getSession($request);
    }

    /**
     * @param  Session  $session
     * @return Session
     */
    protected function startSession(Request $request, $session)
    {
        try {
            return parent::startSession($request, $session);
        } catch (PredisException $exception) {
            $this->valkey->failed($exception);
            $this->metrics->degraded('valkey', 'session_start', $exception);
            if (! ($request->isMethod('GET') || $request->isMethod('HEAD'))) {
                $this->arraySession();

                throw new HttpException(503, 'unavailable', $exception, ['Retry-After' => (string) self::RETRY_AFTER]);
            }
            $this->degrade($request, 'valkey');
            $this->ephemeral = true;

            return parent::startSession($request, $this->arraySession());
        }
    }

    protected function addCookieToResponse(Response $response, Session $session): void
    {
        if ($this->ephemeral) {
            return;
        }
        $this->dropping = $this->idle($session);
        if (! $this->dropping) {
            parent::addCookieToResponse($response, $session);

            return;
        }
        if ($this->hadCookie) {
            $config = $this->manager->getSessionConfig();
            $response->headers->setCookie(new Cookie(
                $session->getName(),
                '',
                1,
                is_string($config['path'] ?? null) ? $config['path'] : '/',
                is_string($config['domain'] ?? null) ? $config['domain'] : null,
                (bool) ($config['secure'] ?? false),
                true,
                false,
                Cookie::SAMESITE_LAX,
            ));
        }
    }

    /** @param Request $request */
    protected function saveSession($request): void
    {
        if ($this->ephemeral) {
            return;
        }
        try {
            if ($this->dropping) {
                $session = $request->session();
                if ($this->hadCookie) {
                    $session->getHandler()->destroy($session->getId());
                }
                $session->flush();
                $this->metrics->increment('doxland_web_sessions_total', ['result' => 'dropped']);

                return;
            }
            parent::saveSession($request);
        } catch (PredisException $exception) {
            $this->valkey->failed($exception);
            $this->metrics->degraded('valkey', 'session_save', $exception);
        }
    }

    private function idle(Session $session): bool
    {
        if ($this->auth->guard()->check()) {
            return false;
        }
        foreach (self::KEEPS as $key) {
            if ($session->has($key)) {
                return false;
            }
        }
        foreach (['_flash.new', '_flash.old'] as $key) {
            $flash = $session->get($key);
            if (is_array($flash) && $flash !== []) {
                return false;
            }
        }

        return true;
    }

    private function hasSessionCookie(Request $request): bool
    {
        $value = $request->cookies->get($this->config->string('session.cookie'));

        return is_string($value) && $value !== '';
    }

    private function arraySession(): Session
    {
        return $this->sealed()->startEphemeral();
    }

    private function sealed(): SealedSessionManager
    {
        if (! $this->manager instanceof SealedSessionManager) {
            throw new HttpException(503, 'unavailable', null, ['Retry-After' => (string) self::RETRY_AFTER]);
        }

        return $this->manager;
    }

    private function degrade(Request $request, string $dependency): void
    {
        $request->attributes->set(self::EPHEMERAL, $dependency);
        Log::info('degraded request', ['event' => 'degraded', 'kind' => $dependency, 'method' => $request->getMethod()]);
    }

    private function refuse(Request $request): Response
    {
        Log::info('degraded request', ['event' => 'degraded', 'kind' => 'valkey', 'method' => $request->getMethod(), 'outcome' => 'refused']);
        $request->setLaravelSession($this->arraySession());
        try {
            return self::unavailableResponse();
        } finally {
            $this->sealed()->endEphemeral();
        }
    }
}
