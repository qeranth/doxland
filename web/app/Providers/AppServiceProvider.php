<?php

declare(strict_types=1);

namespace App\Providers;

use App\Auth\Keys;
use App\Auth\PasswordHasher;
use App\Core\CollectionApi;
use App\Core\CoreClient;
use App\Core\Data\Intel\Kind;
use App\Core\Data\Intel\Vocabulary;
use App\Core\Languages;
use App\Core\MisconfiguredService;
use App\Core\PowChallenges;
use App\Core\Signer;
use App\Core\SiteStats;
use App\Core\SocialApi;
use App\Http\ViewData\KeyringComposer;
use App\Keyd\KeyCache;
use App\Keyd\Keyd;
use App\Keyd\LocalKeyd;
use App\Keyd\SocketKeyd;
use App\Pay\PayClient;
use App\Seal\EpochSeals;
use App\Seal\ObjectKeys;
use App\Seal\Seals;
use App\Seal\Tags;
use App\Support\CsrfTokens;
use App\Support\Deadline;
use App\Support\FormTokens;
use App\Support\I18n\ClientCatalog;
use App\Support\I18n\Locales;
use App\Support\I18n\PluralSelector;
use App\Support\Integrity\Subresources;
use App\Support\Internal\Breakers;
use App\Support\Internal\CircuitBreaker;
use App\Support\Internal\ServiceClient;
use App\Support\MaskedTokens;
use App\Support\Metrics;
use App\Support\PageId;
use App\Support\Phases;
use App\Support\RequestId;
use App\Support\Session\SealedSessionManager;
use App\Support\StateFile;
use App\Support\TimedBladeEngine;
use App\Support\Tracing\OtlpExporter;
use App\Support\Tracing\Spans;
use App\Support\Tracing\TraceContext;
use App\Support\ValkeyHealth;
use App\Telegram\TgClient;
use App\View\Composers\ErrorComposer;
use App\View\Composers\SiteComposer;
use Closure;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Events\QueryExecuted;
use Illuminate\Foundation\Vite;
use Illuminate\Hashing\HashManager;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Redis\Events\CommandExecuted;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Redis;
use Illuminate\Support\Facades\Route;
use Illuminate\Support\Facades\View;
use Illuminate\Support\ServiceProvider;
use Illuminate\Translation\Translator;
use Illuminate\View\Engines\EngineResolver;

final class AppServiceProvider extends ServiceProvider
{
    public const SWITCHES = ['nav' => 'DOXLAND_NAV', 'messages' => 'DOXLAND_MESSAGES', 'public_photos' => 'DOXLAND_PUBLIC_PHOTOS', 'db_persistent' => 'DOXLAND_DB_PERSISTENT', 'api_session' => 'DOXLAND_API_SESSION', 'events' => 'DOXLAND_EVENTS'];

    public function register(): void
    {
        $this->app->singleton(Signer::class, static fn (): Signer => Signer::fromConfig(
            config('doxland.core.key_id'),
            config('doxland.core.key'),
        ));
        $this->app->scoped(Phases::class);
        $this->app->scoped(Keyd::class, static fn (Application $app): Keyd => self::keyd(
            config('doxland.keyd.socket'),
            (string) $app->environment(),
            static function (string $reason) use ($app): void {
                Log::warning('key service call failed', ['kind' => 'keyd_failed', 'reason' => $reason]);
                $app->make(Metrics::class)->increment('doxland_web_keyd_errors_total', ['reason' => $reason]);
            },
            static fn (Closure $work): mixed => $app->make(Phases::class)->measure('keyd', $work),
        ));
        $this->app->scoped(KeyCache::class);
        $this->app->scoped(Tags::class);
        $this->app->scoped(ObjectKeys::class);
        $this->app->scoped(Seals::class);
        $this->app->scoped(EpochSeals::class);
        $this->app->extend('session', static fn (mixed $manager, Application $app): SealedSessionManager => new SealedSessionManager($app));
        $this->app->singleton(PasswordHasher::class, static fn (): PasswordHasher => PasswordHasher::fromConfig(config('hashing.argon')));
        $this->app->extend('hash', static function (mixed $manager, Application $app): mixed {
            if ($manager instanceof HashManager) {
                $manager->extend('argon2id', fn (): PasswordHasher => $app->make(PasswordHasher::class));
            }

            return $manager;
        });
        $this->app->singleton(Locales::class, static fn (): Locales => Locales::fromConfig(
            config('doxland.locales'),
            config('doxland.fallback_locale'),
        ));
        $this->app->singleton(ClientCatalog::class);
        $this->app->extend('translator', static function (mixed $translator, Application $app): mixed {
            if ($translator instanceof Translator) {
                $translator->setSelector(new PluralSelector($app->make(Locales::class)));
            }

            return $translator;
        });
        $this->app->scoped(ValkeyHealth::class, static fn (Application $app): ValkeyHealth => new ValkeyHealth(
            new StateFile(config()->string('doxland.valkey_health_file')),
            $app->make('redis'),
            new StateFile(config()->string('doxland.metrics_spill_file')),
        ));
        $this->app->scoped(Metrics::class, static fn (Application $app): Metrics => new Metrics(
            $app->make('redis'),
            $app->make(ValkeyHealth::class),
            new StateFile(config()->string('doxland.metrics_spill_file')),
        ));
        $this->app->scoped(RequestId::class);
        $this->app->scoped(PageId::class);
        $this->app->scoped(MaskedTokens::class);
        $this->app->scoped(CsrfTokens::class);
        $this->app->scoped(TraceContext::class);
        $this->app->scoped(Deadline::class);
        $this->app->scoped(OtlpExporter::class, static fn (Application $app): OtlpExporter => new OtlpExporter(
            $app->make(HttpFactory::class),
            OtlpExporter::endpoint(config('doxland.tracing.otlp_endpoint')),
            $app->make(Metrics::class),
        ));
        $this->app->scoped(Spans::class, static fn (Application $app): Spans => new Spans(
            $app->make(TraceContext::class),
            $app->make(OtlpExporter::class)->enabled(),
        ));
        $this->app->scoped(Breakers::class, static fn (Application $app): Breakers => new Breakers(
            new CircuitBreaker(new StateFile(config()->string('doxland.core.breaker_file')), $app->make(Metrics::class), 'core'),
            new CircuitBreaker(new StateFile(config()->string('doxland.pay.breaker_file')), $app->make(Metrics::class), 'pay'),
            new CircuitBreaker(new StateFile(config()->string('doxland.tg.breaker_file')), $app->make(Metrics::class), 'tg'),
        ));
        $this->app->scoped(CoreClient::class, static fn (Application $app): CoreClient => new CoreClient(
            $app->make(HttpFactory::class),
            $app->make(Signer::class),
            $app->make(RequestId::class),
            $app->make(Metrics::class),
            $app->make(Breakers::class)->core,
            $app->make(Deadline::class),
            $app->make(TraceContext::class),
            $app->make(Spans::class),
            config()->string('doxland.core.internal_url'),
            config()->float('doxland.core.connect_timeout'),
            config()->float('doxland.core.timeout'),
            $app->make(PageId::class),
            $app->make(Phases::class),
        ));
        $this->app->scoped(PayClient::class, static fn (Application $app): PayClient => new PayClient(
            self::serviceClient($app, 'pay', Signer::PAY_ALGORITHM, 'DOXLAND_PAY_HMAC_KEY'),
            $app->make(Cache::class),
            $app->make(ValkeyHealth::class),
        ));
        $this->app->scoped(TgClient::class, static fn (Application $app): TgClient => new TgClient(
            self::serviceClient($app, 'tg', Signer::TG_ALGORITHM, 'DOXLAND_TG_HMAC_KEY'),
            self::telegramName(config('doxland.tg.bot_username'), 'DOXLAND_TG_BOT_USERNAME'),
            self::telegramName(config('doxland.tg.channel_username'), 'DOXLAND_TG_CHANNEL_USERNAME'),
        ));
        $this->app->scoped(FormTokens::class);
        $this->app->scoped(Languages::class);
        $this->app->scoped(SiteStats::class);
        $this->app->scoped(PowChallenges::class);
        $this->app->scoped(CollectionApi::class);
        $this->app->scoped(SocialApi::class);
        $this->app->singleton(Subresources::class, fn (Application $app): Subresources => new Subresources(
            public_path('build/integrity.json'),
            $app->environment('production'),
        ));
    }

    public function boot(): void
    {
        Model::shouldBeStrict();
        Model::automaticallyEagerLoadRelationships(false);

        Route::pattern('id', '[0-9A-Za-z]{12}');
        Route::pattern('uuid', '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}');
        Route::pattern('username', '[a-z0-9_]{3,24}');
        Route::pattern('cursor', '[A-Za-z0-9_-]{16,200}');
        Route::pattern('query', '[^/]{1,300}');
        Route::pattern('token', '[A-Za-z0-9_-]{43}');
        Route::pattern('view', implode('|', Vocabulary::ROUTE_VIEWS));
        Route::pattern('kind', Kind::PATTERN);
        Route::pattern('week', '20[0-9]{2}-w(?:0[1-9]|[1-4][0-9]|5[0-3])');
        Route::pattern('tag', '[a-z][a-z0-9]{1,4}');
        Route::pattern('att', '[0-9a-f]{32}');
        Route::pattern('position', '[0-9]|[12][0-9]|3[01]');
        Route::pattern('variant', 'thumb|medium|display|full');
        Route::pattern('gid', '[A-Za-z0-9_-]{21}[AQgw]');

        $subresources = $this->app->make(Subresources::class);
        $attributes = static fn (string $src, ?string $url, ?array $chunk = null): array => $subresources->attributes($url, $chunk);
        $vite = $this->app->make(Vite::class);
        $vite->useScriptTagAttributes($attributes);
        $vite->useStyleTagAttributes($attributes);
        $vite->usePreloadTagAttributes($attributes);

        $this->instrument();

        View::composer('layouts.site', SiteComposer::class);
        View::composer('account.partials.keyring-island', KeyringComposer::class);
        View::composer(['errors::*', 'errors.*'], ErrorComposer::class);

        config(['doxland.tracing.sample_ratio' => TraceContext::ratio(config('doxland.tracing.sample_ratio'))]);
        OtlpExporter::endpoint(config('doxland.tracing.otlp_endpoint'));
        self::checkHashing($this->app->environment('testing'));
        foreach (self::SWITCHES as $key => $variable) {
            self::checkSwitch(config('doxland.'.$key), $variable);
        }
    }

    private function instrument(): void
    {
        $app = $this->app;
        $app->terminating(static function () use ($app): void {
            if ($app->resolved(Metrics::class)) {
                $app->make(Metrics::class)->flush();
            }
        });
        Redis::enableEvents();
        Event::listen(CommandExecuted::class, static function (CommandExecuted $event) use ($app): void {
            $app->make(Phases::class)->add('valkey', $event->time / 1000);
        });
        DB::listen(static function (QueryExecuted $query) use ($app): void {
            $app->make(Phases::class)->add('db', $query->time / 1000);
        });
        $timed = static function (EngineResolver $resolver) use ($app): void {
            $resolver->register('blade', static function () use ($app): TimedBladeEngine {
                $engine = new TimedBladeEngine($app->make('blade.compiler'), $app->make('files'), $app);
                $app->terminating(static function () use ($engine): void {
                    $engine->forgetCompiledOrNotExpired();
                });

                return $engine;
            });
        };
        if ($app->resolved('view.engine.resolver')) {
            $resolver = $app->make('view.engine.resolver');
            if ($resolver instanceof EngineResolver) {
                $timed($resolver);
            }

            return;
        }
        $app->afterResolving('view.engine.resolver', $timed);
    }

    public static function checkSwitch(mixed $value, string $variable): void
    {
        if ($value !== 'on' && $value !== 'off') {
            throw new MisconfiguredService($variable);
        }
    }

    /**
     * @param  (Closure(string): void)|null  $onFailure
     * @param  (Closure(Closure(): mixed): mixed)|null  $around
     */
    public static function keyd(mixed $socket, string $environment, ?Closure $onFailure = null, ?Closure $around = null): Keyd
    {
        if (is_string($socket) && $socket !== '') {
            return new SocketKeyd($socket, null, null, $onFailure, $around);
        }
        if (! in_array($environment, LocalKeyd::ENVIRONMENTS, true)) {
            throw new MisconfiguredService('DOXLAND_KEYD_SOCKET');
        }

        return new LocalKeyd(hash_hkdf('sha256', Keys::appKey(), 32, "doxland-web-local-keyd-v1\0"), $environment);
    }

    public static function serviceClient(Application $app, string $service, string $algorithm, string $variable): ServiceClient
    {
        $configured = config('doxland.'.$service.'.key');
        foreach (['doxland.core.key', 'doxland.pay.key', 'doxland.tg.key'] as $other) {
            if ($other !== 'doxland.'.$service.'.key' && is_string($configured) && $configured !== '' && config($other) === $configured) {
                throw new MisconfiguredService($variable);
            }
        }
        $breakers = $app->make(Breakers::class);

        return new ServiceClient(
            $app->make(HttpFactory::class),
            Signer::fromConfig(config('doxland.'.$service.'.key_id'), $configured, $algorithm, $variable),
            $app->make(RequestId::class),
            $app->make(Metrics::class),
            $service === 'pay' ? $breakers->pay : $breakers->tg,
            $app->make(Deadline::class),
            $app->make(TraceContext::class),
            $app->make(Spans::class),
            config()->string('doxland.'.$service.'.internal_url'),
            config()->float('doxland.'.$service.'.connect_timeout'),
            config()->float('doxland.'.$service.'.timeout'),
        );
    }

    public static function telegramName(mixed $value, string $variable): string
    {
        if (! is_string($value) || preg_match('/\A[A-Za-z][A-Za-z0-9_]{4,31}\z/', $value) !== 1) {
            throw new MisconfiguredService($variable);
        }

        return $value;
    }

    public static function checkHashing(bool $testing): void
    {
        $hasher = PasswordHasher::fromConfig(config('hashing.argon'));
        if (config('hashing.driver') !== 'argon2id' || ($testing === false && ! $hasher->meetsProductionFloor())) {
            throw new MisconfiguredService('hashing');
        }
    }
}
