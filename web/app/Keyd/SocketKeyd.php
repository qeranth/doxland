<?php

declare(strict_types=1);

namespace App\Keyd;

use App\Core\MisconfiguredService;
use Closure;
use Illuminate\Support\Facades\Log;

final class SocketKeyd implements Keyd
{
    public const CONNECT_TIMEOUT = 0.5;

    public const IO_TIMEOUT = 2.0;

    /** @var resource|null */
    private $stream = null;

    private ?Hello $hello = null;

    private int $requestId;

    /** @var Closure(): resource */
    private readonly Closure $connector;

    /**
     * @param  (Closure(): resource)|null  $connector
     * @param  (Closure(string): void)|null  $onFailure
     * @param  (Closure(Closure(): mixed): mixed)|null  $around
     */
    public function __construct(private readonly string $path, ?Closure $connector = null, ?int $firstRequestId = null, private readonly ?Closure $onFailure = null, private readonly ?Closure $around = null)
    {
        if ($connector === null && (! str_starts_with($path, '/') || mb_strlen($path, '8bit') > 107 || str_contains($path, "\0"))) {
            throw new MisconfiguredService('DOXLAND_KEYD_SOCKET');
        }
        $this->connector = $connector ?? $this->connectUnix(...);
        $this->requestId = $firstRequestId ?? random_int(1, 0x7FFFFFFF);
    }

    public function hello(): Hello
    {
        return $this->guarded(function (): Hello {
            $fields = $this->call(Protocol::OP_HELLO, '', false);
            Protocol::exactLength($fields, 22);
            $state = ord($fields[0]);
            if ($state > 1) {
                throw KeydUnavailable::malformed();
            }
            $hello = new Hello(
                $state === 1,
                ord($fields[1]),
                Protocol::u32($fields, 2),
                Protocol::u64($fields, 6),
                Protocol::u32($fields, 14),
                Protocol::u32($fields, 18),
            );
            $this->hello = $hello;

            return $hello;
        });
    }

    public function newDataKey(int $domain, string $ref): DataKey
    {
        return $this->guarded(function () use ($domain, $ref): DataKey {
            $fields = $this->call(Protocol::OP_NEW_DEK, chr(self::domain($domain)).Protocol::ref($ref), true);
            Protocol::exactLength($fields, 32 + WrappedKey::LENGTH);
            $wrapped = mb_substr($fields, 32, null, '8bit');
            if (! WrappedKey::wellFormed($wrapped)) {
                throw KeydUnavailable::malformed();
            }
            $key = new DataKey(mb_substr($fields, 0, 32, '8bit'), new WrappedKey($domain, $ref, $wrapped));
            sodium_memzero($fields);

            return $key;
        });
    }

    public function unwrap(array $keys): array
    {
        return $this->guarded(function () use ($keys): array {
            $out = [];
            foreach ($this->batches($keys) as $batch) {
                $fields = $this->call(Protocol::OP_UNWRAP, $this->batchFields($batch), true);
                Protocol::exactLength($fields, count($batch) * 33);
                foreach ($batch as $index => $key) {
                    $status = ord($fields[$index * 33]);
                    $bytes = mb_substr($fields, $index * 33 + 1, 32, '8bit');
                    $out[] = $status === Protocol::OK && $bytes !== str_repeat("\0", 32) ? new DataKey($bytes, $key) : null;
                    sodium_memzero($bytes);
                }
                sodium_memzero($fields);
            }

            return $out;
        });
    }

    public function rewrap(array $keys): array
    {
        return $this->guarded(function () use ($keys): array {
            $out = [];
            foreach ($this->batches($keys) as $batch) {
                $fields = $this->call(Protocol::OP_REWRAP, $this->batchFields($batch), true);
                $item = 1 + WrappedKey::LENGTH;
                Protocol::exactLength($fields, count($batch) * $item);
                foreach ($batch as $index => $key) {
                    $status = ord($fields[$index * $item]);
                    $wrapped = mb_substr($fields, $index * $item + 1, WrappedKey::LENGTH, '8bit');
                    $out[] = $status === Protocol::OK && WrappedKey::wellFormed($wrapped) ? new WrappedKey($key->domain, $key->ref, $wrapped) : null;
                }
            }

            return $out;
        });
    }

    public function purposeKey(Purpose $purpose, int $version): ?PurposeKey
    {
        if ($version < 0 || $version > 0xFFFFFFFF) {
            return null;
        }

        return $this->guarded(function () use ($purpose, $version): ?PurposeKey {
            $fields = $this->call(Protocol::OP_PURPOSE_KEY, chr($purpose->value).pack('N', $version), true, true);
            if ($fields === null) {
                return null;
            }
            Protocol::exactLength($fields, 44);
            $key = new PurposeKey($purpose, Protocol::u32($fields, 0), mb_substr($fields, 4, 32, '8bit'), Protocol::u64($fields, 36));
            sodium_memzero($fields);

            return $key;
        });
    }

    public function reportUsage(int $generation, int $domain, int $rows): void
    {
        if ($generation < 1 || $generation > 0xFFFFFFFF || $rows < 0) {
            return;
        }
        $this->guarded(function () use ($generation, $domain, $rows): bool {
            Protocol::exactLength($this->call(Protocol::OP_GEN_USAGE, pack('N', $generation).chr(self::domain($domain)).pack('J', $rows), true), 0);

            return true;
        });
    }

    public function __destruct()
    {
        $this->close();
    }

    /**
     * @template T
     *
     * @param  Closure(): T  $work
     * @return T
     */
    private function guarded(Closure $work): mixed
    {
        try {
            if ($this->around === null) {
                return $work();
            }
            /** @var T $result */
            $result = ($this->around)($work);

            return $result;
        } catch (KeydUnavailable $failure) {
            throw $this->fail($failure);
        }
    }

    /**
     * @return ($soft is true ? string|null : string)
     */
    private function call(int $op, string $fields, bool $needsUnsealed, bool $soft = false): ?string
    {
        if ($needsUnsealed) {
            $hello = $this->hello ?? $this->hello();
            if (! $hello->unsealed) {
                throw KeydUnavailable::sealed();
            }
        }
        $id = $this->nextId();
        $stream = $this->stream();
        $this->write($stream, Protocol::frame($op, $id, $fields));
        $body = $this->read($stream, Protocol::frameLength($this->read($stream, 4)));
        [$status, $answer] = Protocol::response($body, $id);
        sodium_memzero($body);
        if ($status === Protocol::OK) {
            return $answer;
        }
        if ($soft && in_array($status, [Protocol::UNKNOWN_GENERATION, Protocol::RETIRED_GENERATION, Protocol::AUTH_FAILED], true)) {
            return null;
        }
        if ($status === Protocol::DENIED) {
            Log::critical('key service denied an operation', ['kind' => 'keyd_denied', 'op' => $op]);
        }
        if ($status === Protocol::SEALED) {
            $this->hello = null;
        }

        throw KeydUnavailable::of(Protocol::STATUS_REASONS[$status] ?? 'failed');
    }

    /**
     * @param  list<WrappedKey>  $keys
     * @return list<list<WrappedKey>>
     */
    private function batches(array $keys): array
    {
        $batches = [];
        $current = [];
        $size = 2;
        foreach ($keys as $key) {
            $length = Protocol::itemLength($key);
            if ($current !== [] && (count($current) >= self::MAX_BATCH || Protocol::HEADER + $size + $length > Protocol::MAX_FRAME)) {
                $batches[] = $current;
                $current = [];
                $size = 2;
            }
            $current[] = $key;
            $size += $length;
        }
        if ($current !== []) {
            $batches[] = $current;
        }

        return $batches;
    }

    /** @param list<WrappedKey> $batch */
    private function batchFields(array $batch): string
    {
        $fields = pack('n', count($batch));
        foreach ($batch as $key) {
            $fields .= Protocol::item($key);
        }

        return $fields;
    }

    private function nextId(): int
    {
        $this->requestId = ($this->requestId + 1) & 0xFFFFFFFF;

        return $this->requestId;
    }

    /** @return resource */
    private function stream()
    {
        if ($this->stream === null) {
            $this->stream = ($this->connector)();
            stream_set_timeout($this->stream, (int) self::IO_TIMEOUT, (int) ((self::IO_TIMEOUT - floor(self::IO_TIMEOUT)) * 1_000_000));
        }

        return $this->stream;
    }

    /** @return resource */
    private function connectUnix()
    {
        $stream = @stream_socket_client('unix://'.$this->path, $code, $message, self::CONNECT_TIMEOUT);
        if (! is_resource($stream)) {
            Log::error('key service unreachable', ['kind' => 'keyd_unreachable']);

            throw KeydUnavailable::unreachable();
        }

        return $stream;
    }

    /** @param resource $stream */
    private function write($stream, string $frame): void
    {
        $total = mb_strlen($frame, '8bit');
        $done = 0;
        while ($done < $total) {
            $written = @fwrite($stream, mb_substr($frame, $done, null, '8bit'));
            if ($written === false || $written === 0) {
                throw KeydUnavailable::unreachable();
            }
            $done += $written;
        }
    }

    /** @param resource $stream */
    private function read($stream, int $length): string
    {
        $buffer = '';
        while (mb_strlen($buffer, '8bit') < $length) {
            $chunk = @fread($stream, max(1, $length - mb_strlen($buffer, '8bit')));
            if (! is_string($chunk) || $chunk === '') {
                throw KeydUnavailable::unreachable();
            }
            $buffer .= $chunk;
        }

        return $buffer;
    }

    private function fail(KeydUnavailable $failure): KeydUnavailable
    {
        $this->close();
        if ($this->onFailure !== null) {
            ($this->onFailure)($failure->reason);
        }

        return $failure;
    }

    private function close(): void
    {
        if ($this->stream !== null) {
            @fclose($this->stream);
            $this->stream = null;
        }
        $this->hello = null;
    }

    private static function domain(int $domain): int
    {
        if ($domain < Domain::FIRST || $domain > Domain::LAST) {
            throw KeydUnavailable::of('denied');
        }

        return $domain;
    }
}
