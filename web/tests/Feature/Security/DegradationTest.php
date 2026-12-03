<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use App\Support\Clock;
use App\Support\DatabaseUnavailable;
use App\Support\StateFile;
use App\Support\ValkeyHealth;
use Illuminate\Database\LostConnectionException;
use Illuminate\Database\QueryException;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Route;
use Illuminate\Support\Facades\Session;
use PDOException;
use Predis\PredisException;
use RuntimeException;
use SessionHandlerInterface;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class DegradationTest extends TestCase
{
    use FakesCore;

    protected function setUp(): void
    {
        parent::setUp();
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $this->core('GET /archive', Http::response(['items' => [], 'next' => null]));
    }

    private function valkeyDown(): void
    {
        $now = Clock::now();
        mkdir($this->stateDirectory(), 0700, true);
        file_put_contents(config()->string('doxland.valkey_health_file'), json_encode(['down_until' => $now + 2.0, 'last_ping' => $now], JSON_PRESERVE_ZERO_FRACTION));
    }

    /** @param \Closure(): never $action */
    private function route(string $method, string $path, \Closure $action): void
    {
        Route::middleware('web')->match([$method], $path, $action);
        $this->app['router']->getRoutes()->refreshNameLookups();
    }

    public function test_reads_render_without_a_session_while_valkey_is_down(): void
    {
        $this->freezeTime();
        $this->valkeyDown();
        $this->withUnencryptedCookie('doxland_session', 'whatever')->get('/archive')->assertOk()->assertCookieMissing('doxland_session')->assertDontSee('name="doxland-session"', false);
        $this->assertCount(1, $this->coreRequests('GET /archive'));
    }

    public function test_writes_answer_503_with_a_short_retry_while_valkey_is_down(): void
    {
        $this->freezeTime();
        $this->valkeyDown();
        foreach (['/new', '/login', '/language', '/search'] as $path) {
            $this->post($path, ['form_token' => 'x'])->assertStatus(503)->assertHeader('Retry-After', '5')->assertCookieMissing('doxland_session');
        }
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_valkey_comes_back_after_a_successful_ping(): void
    {
        $this->freezeTime();
        $this->valkeyDown();
        $this->travel(1)->seconds();
        $health = $this->app->make(ValkeyHealth::class);
        $this->assertTrue($health->available());
        $this->assertTrue($health->isUp());
        $this->get('/new')->assertOk()->assertCookieMissing('doxland_session');
        $this->get('/register')->assertOk()->assertCookie('doxland_session');
    }

    public function test_a_valkey_error_inside_a_request_answers_503_and_marks_it_down(): void
    {
        $this->freezeTime();
        $this->route('GET', '/_test/valkey', static function (): never {
            throw new class('connection refused') extends PredisException {};
        });
        $this->get('/_test/valkey')->assertStatus(503)->assertHeader('Retry-After', '5');
        $this->assertFalse($this->app->make(ValkeyHealth::class)->isUp());
        $state = (new StateFile(config()->string('doxland.valkey_health_file')))->read();
        $this->assertEqualsWithDelta(Clock::now() + ValkeyHealth::DOWN_SECONDS, $state['down_until'] ?? 0, 0.01);
    }

    public function test_a_lost_database_answers_503_with_a_long_retry(): void
    {
        $failures = [
            new QueryException('pgsql', 'select 1', [], new PDOException('SQLSTATE[08006] [7] connection to server failed')),
            new PDOException('SQLSTATE[57P01]: Admin shutdown: terminating connection'),
            new LostConnectionException('Lost connection and no reconnector available.'),
            new RuntimeException('wrapped', 0, new PDOException('SQLSTATE[53300]: too many connections')),
        ];
        foreach ($failures as $index => $failure) {
            $this->route('GET', '/_test/db/'.$index, static function () use ($failure): never {
                throw $failure;
            });
            $this->get('/_test/db/'.$index)->assertStatus(503)->assertHeader('Retry-After', (string) DatabaseUnavailable::RETRY_AFTER);
        }
        $this->assertFalse(DatabaseUnavailable::matches(new QueryException('pgsql', 'select 1', [], new PDOException('SQLSTATE[23505]: unique violation'))));
        $this->assertFalse(DatabaseUnavailable::matches(new RuntimeException('SQLSTATE[08006] in a message only')));
    }

    public function test_a_broken_or_far_future_health_file_counts_as_up(): void
    {
        $this->freezeTime();
        mkdir($this->stateDirectory(), 0700, true);
        $file = config()->string('doxland.valkey_health_file');
        $health = fn (): ValkeyHealth => new ValkeyHealth(new StateFile($file), $this->app->make('redis'));
        foreach (['{', '[]', '{"down_until":"soon"}', '{"down_until":-5}'] as $content) {
            file_put_contents($file, $content);
            $this->assertTrue($health()->isUp(), $content);
        }
        file_put_contents($file, '{"down_until":1e300,"last_ping":0}');
        $this->assertTrue($health()->isUp());
        file_put_contents($file, json_encode(['down_until' => Clock::now() + 1.5, 'last_ping' => Clock::now()]));
        $this->assertFalse($health()->isUp());
        $this->travel(2)->seconds();
        $this->assertTrue($health()->isUp());
    }

    public function test_a_session_store_that_fails_to_start_degrades_reads_and_refuses_writes(): void
    {
        Session::extend('failing', static fn (): SessionHandlerInterface => new class implements SessionHandlerInterface
        {
            public function close(): bool
            {
                return true;
            }

            public function destroy(string $id): bool
            {
                return true;
            }

            public function gc(int $max_lifetime): int
            {
                return 0;
            }

            public function open(string $path, string $name): bool
            {
                return true;
            }

            public function read(string $id): string|false
            {
                throw new class('read timed out') extends PredisException {};
            }

            public function write(string $id, string $data): bool
            {
                return true;
            }
        });
        config(['session.driver' => 'failing']);
        $this->freezeTime();
        $this->get('/login')->assertOk()->assertCookieMissing('doxland_session');
        $this->assertTrue($this->app->make(ValkeyHealth::class)->isUp());
        $this->app->forgetScopedInstances();
        config(['session.driver' => 'failing']);
        $this->get('/register')->assertOk()->assertCookieMissing('doxland_session');
        $this->assertFalse($this->app->make(ValkeyHealth::class)->isUp());

        $this->app->forgetScopedInstances();
        file_put_contents(config()->string('doxland.valkey_health_file'), '{}');
        config(['session.driver' => 'failing']);
        $this->post('/login', ['username' => 'x', 'password_proof' => str_repeat('A', 43)])->assertStatus(503)->assertHeader('Retry-After', '5');
    }
}
