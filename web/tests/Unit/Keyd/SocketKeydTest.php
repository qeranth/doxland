<?php

declare(strict_types=1);

namespace Tests\Unit\Keyd;

use App\Keyd\KeydUnavailable;
use App\Keyd\Protocol;
use App\Keyd\Purpose;
use App\Keyd\SocketKeyd;
use App\Keyd\WrappedKey;
use ReflectionProperty;
use Tests\TestCase;

final class SocketKeydTest extends TestCase
{
    /** @var resource|null */
    private $server = null;

    /** @var resource|null */
    private $client = null;

    protected function tearDown(): void
    {
        foreach ([$this->server, $this->client] as $stream) {
            if (is_resource($stream)) {
                fclose($stream);
            }
        }
        parent::tearDown();
    }

    public function test_hello_reports_the_state_and_epochs(): void
    {
        $keyd = $this->socketKeyd([self::answer(101, Protocol::OK, self::helloFields(true))]);
        $hello = $keyd->hello();
        $this->assertTrue($hello->unsealed);
        $this->assertSame(3, $hello->currentGeneration);
        $this->assertSame(17, $hello->keyringRevision);
        $this->assertSame(20761, $hello->ipEpoch);
        $this->assertSame(498264, $hello->cacheEpoch);
        $this->assertSame(Protocol::frame(Protocol::OP_HELLO, 101, ''), $this->sent());
    }

    public function test_a_sealed_service_refuses_every_key_operation(): void
    {
        $keyd = $this->socketKeyd([self::answer(101, Protocol::OK, self::helloFields(false))]);
        try {
            $keyd->newDataKey(0x20, 'user-1');
            $this->fail('a sealed service handed out a key');
        } catch (KeydUnavailable $failure) {
            $this->assertTrue($failure->isSealed());
        }
        $this->assertSame(Protocol::frame(Protocol::OP_HELLO, 101, ''), $this->sent());
    }

    public function test_new_data_keys_unwrap_in_batches_and_failed_items_stay_empty(): void
    {
        $dek = str_repeat("\x11", 32);
        $wrapped = self::wrapped(3);
        $keyd = $this->socketKeyd([
            self::answer(101, Protocol::OK, self::helloFields(true)),
            self::answer(102, Protocol::OK, $dek.$wrapped),
            self::answer(103, Protocol::OK, "\x00".str_repeat("\x22", 32)."\x06".str_repeat("\0", 32)),
        ]);
        $created = $keyd->newDataKey(0x20, 'user-1');
        $this->assertSame($dek, $created->bytes());
        $this->assertSame(3, $created->wrapped->generation());
        $keys = $keyd->unwrap([new WrappedKey(0x20, 'user-1', $wrapped), new WrappedKey(0x21, '2026-11', $wrapped)]);
        $this->assertSame(str_repeat("\x22", 32), $keys[0]?->bytes());
        $this->assertNull($keys[1]);
        $sent = $this->sent();
        $this->assertStringContainsString(Protocol::frame(Protocol::OP_NEW_DEK, 102, "\x20\x06user-1"), $sent);
        $this->assertStringContainsString(Protocol::frame(Protocol::OP_UNWRAP, 103, "\x00\x02\x20\x06user-1".$wrapped."\x21\x072026-11".$wrapped), $sent);
    }

    public function test_purpose_keys_and_soft_refusals(): void
    {
        $key = str_repeat("\x33", 32);
        $keyd = $this->socketKeyd([
            self::answer(101, Protocol::OK, self::helloFields(true)),
            self::answer(102, Protocol::OK, pack('N', 20761).$key.pack('J', 1793836800)),
            self::answer(103, Protocol::UNKNOWN_GENERATION, ''),
        ]);
        $current = $keyd->purposeKey(Purpose::Ip, 20761);
        $this->assertNotNull($current);
        $this->assertSame(20761, $current->version);
        $this->assertSame($key, $current->bytes());
        $this->assertNull($keyd->purposeKey(Purpose::Ip, 20700));
        $this->assertStringNotContainsString($key, print_r($current, true));
    }

    public function test_malformed_answers_close_the_connection(): void
    {
        $answers = [
            'wrong id' => self::answer(999, Protocol::OK, self::helloFields(true)),
            'wrong magic' => pack('N', 31).'DXK2'."\0".pack('N', 101).self::helloFields(true),
            'short frame' => pack('N', 3).'DXK',
            'oversized frame' => pack('N', 40000).'DXK1',
            'unknown status' => self::answer(101, 9, ''),
            'trailing bytes' => self::answer(101, Protocol::OK, self::helloFields(true)."\0"),
        ];
        foreach ($answers as $name => $answer) {
            $keyd = $this->socketKeyd([$answer]);
            try {
                $keyd->hello();
                $this->fail('accepted an answer with '.$name);
            } catch (KeydUnavailable $failure) {
                $this->assertSame('malformed', $failure->reason, $name);
            }
            $this->assertFalse($this->clientStillOpen($keyd), $name);
        }
    }

    public function test_denied_and_busy_are_failures(): void
    {
        foreach ([Protocol::DENIED => 'denied', Protocol::BUSY => 'busy', Protocol::LIMIT => 'limit'] as $status => $reason) {
            $keyd = $this->socketKeyd([self::answer(101, Protocol::OK, self::helloFields(true)), self::answer(102, $status, '')]);
            try {
                $keyd->newDataKey(0x20, 'user-1');
                $this->fail('accepted status '.$reason);
            } catch (KeydUnavailable $failure) {
                $this->assertSame($reason, $failure->reason);
            }
        }
    }

    public function test_every_failure_is_reported_once_with_its_reason(): void
    {
        $reasons = [];
        $pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
        $this->assertIsArray($pair);
        [$this->client, $this->server] = $pair;
        fwrite($this->server, self::answer(101, Protocol::OK, self::helloFields(true)).self::answer(102, Protocol::BUSY, ''));
        $client = $this->client;
        $keyd = new SocketKeyd('/unused', static fn () => $client, 100, static function (string $reason) use (&$reasons): void {
            $reasons[] = $reason;
        });
        try {
            $keyd->newDataKey(0x20, 'user-1');
            $this->fail('a busy key service was accepted');
        } catch (KeydUnavailable $failure) {
            $this->assertSame(['busy'], $reasons);
            $this->assertSame('busy', $failure->reason);
        }
    }

    public function test_domains_outside_the_web_range_are_never_sent(): void
    {
        $keyd = $this->socketKeyd([self::answer(101, Protocol::OK, self::helloFields(true))]);
        $this->expectException(KeydUnavailable::class);
        $keyd->newDataKey(0x01, 'Ab3dE5gH9jK1');
    }

    public function test_large_batches_are_split_into_frames(): void
    {
        $wrapped = self::wrapped(1);
        $keys = [];
        for ($i = 0; $i < 300; $i++) {
            $keys[] = new WrappedKey(0x20, mb_str_pad((string) $i, 64, 'r'), $wrapped);
        }
        $first = 32768 - Protocol::HEADER - 2;
        $perFrame = min(256, intdiv($first, 2 + 64 + 81));
        $answers = [self::answer(101, Protocol::OK, self::helloFields(true))];
        $remaining = 300;
        $id = 102;
        while ($remaining > 0) {
            $count = min($perFrame, $remaining);
            $answers[] = self::answer($id++, Protocol::OK, str_repeat("\x00".str_repeat("\x44", 32), $count));
            $remaining -= $count;
        }
        $keyd = $this->socketKeyd($answers);
        $this->assertCount(300, array_filter($keyd->unwrap($keys)));
    }

    /** @param list<string> $answers */
    private function socketKeyd(array $answers): SocketKeyd
    {
        foreach ([$this->server, $this->client] as $stream) {
            if (is_resource($stream)) {
                fclose($stream);
            }
        }
        $pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
        $this->assertIsArray($pair);
        [$this->client, $this->server] = $pair;
        stream_set_write_buffer($this->server, 0);
        foreach ($answers as $answer) {
            fwrite($this->server, $answer);
        }
        $client = $this->client;

        return new SocketKeyd('/unused', static fn () => $client, 100);
    }

    private function sent(): string
    {
        $this->assertIsResource($this->server);
        stream_set_blocking($this->server, false);
        $data = stream_get_contents($this->server);

        return is_string($data) ? $data : '';
    }

    private function clientStillOpen(SocketKeyd $keyd): bool
    {
        $reflection = new ReflectionProperty($keyd, 'stream');

        return $reflection->getValue($keyd) !== null;
    }

    private static function answer(int $id, int $status, string $fields): string
    {
        $body = 'DXK1'.chr($status).pack('N', $id).$fields;

        return pack('N', mb_strlen($body, '8bit')).$body;
    }

    private static function helloFields(bool $unsealed): string
    {
        return chr($unsealed ? 1 : 0).chr(2).pack('N', 3).pack('J', 17).pack('N', 20761).pack('N', 498264);
    }

    private static function wrapped(int $generation): string
    {
        return 'DXW1'."\x01".pack('N', $generation).str_repeat("\x55", 24).str_repeat("\x66", 48);
    }
}
