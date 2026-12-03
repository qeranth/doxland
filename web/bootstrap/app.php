<?php

declare(strict_types=1);

use App\Api\Errors;
use App\Api\Middleware\Authorize;
use App\Api\Middleware\Boundary;
use App\Api\Middleware\Csrf;
use App\Auth\Middleware\EnsureSessionIsValid;
use App\Auth\Middleware\RequireAdmin;
use App\Auth\Middleware\RequirePasskeys;
use App\Auth\Middleware\RequireRecentPassword;
use App\Auth\Middleware\RequireStaff;
use App\Auth\Middleware\RequireTwoFactor;
use App\Auth\ReturnPath;
use App\Core\CoreUnavailable;
use App\Core\MisconfiguredService;
use App\Core\PrefetchRefused;
use App\Http\Controllers\Account\TelegramController;
use App\Http\Controllers\Internal\MetricsController;
use App\Http\Middleware\ApplyUserLocale;
use App\Http\Middleware\AssignRequestId;
use App\Http\Middleware\ClassifyPage;
use App\Http\Middleware\CleanUrls;
use App\Http\Middleware\GuestNotices;
use App\Http\Middleware\LogRequest;
use App\Http\Middleware\MaskTokens;
use App\Http\Middleware\NavProtocol;
use App\Http\Middleware\OnionOrigin;
use App\Http\Middleware\PageCache;
use App\Http\Middleware\RequireMessages;
use App\Http\Middleware\ResolveLocale;
use App\Http\Middleware\ResponseClass;
use App\Http\Middleware\ResponsePolicy;
use App\Http\Middleware\SecurityHeaders;
use App\Http\Middleware\StartSession;
use App\Http\Middleware\TraceRequest;
use App\Http\Middleware\TrackPageView;
use App\Http\Middleware\VerifyCsrfToken;
use App\Keyd\KeydUnavailable;
use App\Support\CodePrefs;
use App\Support\DatabaseUnavailable;
use App\Support\Internal\ServiceUnavailable;
use App\Support\Metrics;
use App\Support\Onion;
use App\Support\Prefs\Shortcuts;
use App\Support\Prefs\Themes;
use App\Support\ValkeyHealth;
use Illuminate\Cookie\Middleware\AddQueuedCookiesToResponse;
use Illuminate\Cookie\Middleware\EncryptCookies;
use Illuminate\Foundation\Application;
use Illuminate\Foundation\Configuration\Exceptions;
use Illuminate\Foundation\Configuration\Middleware;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Middleware\HandleCors;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Routing\Middleware\SubstituteBindings;
use Illuminate\Session\Middleware\StartSession as BaseStartSession;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Route;
use Predis\PredisException;
use Symfony\Component\HttpKernel\Exception\HttpException;

Request::setAllowedHttpMethodOverride([]);

return Application::configure(basePath: dirname(__DIR__))
    ->withRouting(
        web: __DIR__.'/../routes/web.php',
        commands: __DIR__.'/../routes/console.php',
        health: '/up',
        then: static function (): void {
            Route::get('/_internal/metrics', MetricsController::class)->name('internal.metrics');
            Route::prefix('api/v1')->middleware('api.v1')->name('api.')->group(__DIR__.'/../routes/api.php');
        },
    )
    ->withMiddleware(function (Middleware $middleware): void {
        $middleware->trustProxies(
            at: OnionOrigin::PROXIES,
            headers: Request::HEADER_X_FORWARDED_FOR | Request::HEADER_X_FORWARDED_PROTO | Request::HEADER_X_FORWARDED_HOST | Request::HEADER_X_FORWARDED_PORT,
        );
        $middleware->trustHosts(at: Onion::trustedHosts(...), subdomains: false);
        $middleware->remove(HandleCors::class);
        $middleware->prepend([
            LogRequest::class,
            AssignRequestId::class,
            TraceRequest::class,
            SecurityHeaders::class,
            OnionOrigin::class,
            ResolveLocale::class,
            CleanUrls::class,
        ]);
        $middleware->encryptCookies(except: [
            ResolveLocale::cookieName(true),
            ResolveLocale::cookieName(false),
            CodePrefs::cookieName(true),
            CodePrefs::cookieName(false),
            Themes::cookieName(true),
            Themes::cookieName(false),
            Shortcuts::cookieName(true),
            Shortcuts::cookieName(false),
        ]);
        $middleware->trimStrings(except: [
            'content',
            'password',
            'password_confirmation',
            'current_password',
            'delete_token',
            'body',
            'passkey_response',
            'stepup_response',
            'review_token',
            'password_proof',
            'current_password_proof',
            'new_password_proof',
            'vault_wrap',
            'vault_entry',
            ...TelegramController::WIDGET_FIELDS,
        ]);
        $middleware->web(
            append: [
                'doxland.session',
                ClassifyPage::class,
                ApplyUserLocale::class,
                GuestNotices::class,
                MaskTokens::class,
            ],
            prepend: [
                TrackPageView::class,
                ResponsePolicy::class,
                NavProtocol::class,
                PageCache::class,
            ],
            replace: [
                BaseStartSession::class => StartSession::class,
                PreventRequestForgery::class => VerifyCsrfToken::class,
            ],
        );
        $middleware->group('api.v1', [
            Boundary::class,
            EncryptCookies::class,
            AddQueuedCookiesToResponse::class,
            StartSession::class,
            'doxland.session',
            Csrf::class,
            Authorize::class,
            SubstituteBindings::class,
        ]);
        $middleware->redirectGuestsTo(static fn (Request $request): string => ReturnPath::loginUrl($request));
        $middleware->alias([
            'doxland.session' => EnsureSessionIsValid::class,
            'doxland.reauth' => RequireRecentPassword::class,
            'doxland.staff' => RequireStaff::class,
            'doxland.admin' => RequireAdmin::class,
            'doxland.2fa' => RequireTwoFactor::class,
            'doxland.passkeys' => RequirePasskeys::class,
            'doxland.class' => ResponseClass::class,
            'doxland.messages' => RequireMessages::class,
        ]);
    })
    ->withExceptions(function (Exceptions $exceptions): void {
        $exceptions->render(static fn (Throwable $exception, Request $request): ?JsonResponse => Errors::isApi($request) ? Errors::from($exception) : null);
        $exceptions->dontFlash(['password', 'password_confirmation', 'current_password', 'paste_password', 'delete_token', 'totp_code', 'recovery_code', 'content', 'code', 'passkey_response', 'stepup_response', 'review_token', 'password_proof', 'current_password_proof', 'new_password_proof', 'vault_wrap', 'vault_entry']);
        $exceptions->shouldRenderJsonWhen(static fn (): bool => false);
        $exceptions->dontReport([ServiceUnavailable::class, KeydUnavailable::class, PrefetchRefused::class]);
        $exceptions->render(static fn (PrefetchRefused $exception): Response => NavProtocol::refused());
        $exceptions->report(static function (CoreUnavailable $exception): bool {
            Log::warning('core unavailable', ['kind' => 'core', 'reason' => $exception->reason, 'field' => $exception->field]);

            return false;
        });
        $exceptions->report(static function (MisconfiguredService $exception): bool {
            Log::critical('misconfigured service', ['code' => $exception->variable]);

            return false;
        });
        $exceptions->report(static function (PredisException $exception): bool {
            app(ValkeyHealth::class)->failed($exception);

            return false;
        });
        $exceptions->report(static function (Throwable $exception): ?bool {
            if (! DatabaseUnavailable::matches($exception)) {
                return null;
            }
            Log::error('database unavailable', ['kind' => 'database', 'error_kind' => $exception::class, 'state' => DatabaseUnavailable::state($exception)]);
            app(Metrics::class)->increment('doxland_web_degraded_total', ['part' => 'database']);

            return false;
        });
        $unavailable = static function (int $retryAfter, bool $withoutSession = false, ?string $code = null): Response {
            if ($withoutSession) {
                config(['session.driver' => 'array']);
            }

            $headers = ['Retry-After' => (string) max(1, min(3600, $retryAfter))];

            return response()->view('errors.503', ['exception' => new HttpException(503, 'unavailable', null, $headers), 'errorCode' => $code], 503, $headers);
        };
        $exceptions->render(static fn (CoreUnavailable $exception): Response => $unavailable($exception->retryAfter));
        $exceptions->render(static fn (ServiceUnavailable $exception): Response => $unavailable($exception->retryAfter, false, $exception->code()));
        $exceptions->render(static fn (MisconfiguredService $exception): Response => $unavailable(CoreUnavailable::DEFAULT_RETRY_AFTER));
        $exceptions->render(static fn (KeydUnavailable $exception): Response => $unavailable(KeydUnavailable::RETRY_AFTER, true, $exception->isSealed() ? 'starting' : null));
        $exceptions->render(static fn (PredisException $exception): Response => $unavailable(StartSession::RETRY_AFTER, true));
        $exceptions->render(static fn (Throwable $exception): ?Response => DatabaseUnavailable::matches($exception)
            ? $unavailable(DatabaseUnavailable::RETRY_AFTER)
            : null);
    })->create();
