<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Support\Metrics;
use App\Support\Phases;
use Closure;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Redis\Connections\Connection;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class RequestPhasesTest extends TestCase
{
    use FakesCore;

    public function test_nested_measurements_count_once_and_unknown_phases_are_refused(): void
    {
        $phases = new Phases;
        $phases->measure('keyd', static fn (): int => $phases->measure('keyd', static fn (): int => 1));
        $phases->add('db', 0.002);
        $phases->add('db', -1.0);
        $phases->add('db', NAN);
        $seconds = $phases->seconds();
        $this->assertSame(['keyd', 'db'], array_keys($seconds));
        $this->assertSame(0.002, $seconds['db']);
        $this->assertSame(['core_ms' => 0, 'valkey_ms' => 0, 'keyd_ms' => 0, 'db_ms' => 2, 'view_ms' => 0], $phases->milliseconds());
        $this->expectException(InvalidArgumentException::class);
        $phases->add('network', 1.0);
    }

    public function test_a_request_writes_its_metrics_in_one_command_after_the_response(): void
    {
        $connection = new class extends Connection
        {
            /** @var list<array{0: string, 1: array<array-key, mixed>}> */
            public array $calls = [];

            /** @param array<array-key, mixed> $parameters */
            public function command($method, array $parameters = []): int
            {
                $this->calls[] = [$method, $parameters];

                return 1;
            }

            /**
             * @param  array<array-key, mixed>|string  $channels
             * @param  Closure(mixed): void  $callback
             */
            public function createSubscription($channels, Closure $callback, $method = 'subscribe'): void {}
        };
        $this->app->instance('redis', new class($connection) implements RedisFactory
        {
            public function __construct(private readonly Connection $connection) {}

            public function connection($name = null): Connection
            {
                return $this->connection;
            }
        });
        $this->get('/tos')->assertOk();
        $writes = array_values(array_filter($connection->calls, static fn (array $call): bool => in_array($call[0], ['hincrby', 'eval'], true)
            && in_array(Metrics::KEY, $call[1], true)));
        $this->assertCount(1, $writes);
        $this->assertSame('eval', $writes[0][0]);
        $fields = array_values(array_filter(array_slice($writes[0][1], 3), is_string(...)));
        $this->assertContains('doxland_web_page_seconds_count{route="tos"}', $fields);
        $this->assertNotSame([], array_filter($fields, static fn (string $field): bool => str_starts_with($field, 'doxland_web_request_phase_seconds_count{phase="view"}')));
    }
}
