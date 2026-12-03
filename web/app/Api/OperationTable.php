<?php

declare(strict_types=1);

namespace App\Api;

final class OperationTable
{
    public const MAX_PATH_BYTES = 1024;

    /** @var array<string, Operation> */
    private array $byId = [];

    /** @param array<string, array<string, mixed>> $rows */
    public function __construct(array $rows = Operations::ALL)
    {
        foreach ($rows as $id => $row) {
            $this->byId[$id] = Operation::fromRow($id, $row);
        }
    }

    public function get(string $id): ?Operation
    {
        return $this->byId[$id] ?? null;
    }

    /** @return array<string, Operation> */
    public function all(): array
    {
        return $this->byId;
    }

    /** @return array{0: Operation, 1: array<string, string>}|null */
    public function match(string $method, string $path, ?string $owner = null): ?array
    {
        $found = $this->candidates($path, $owner);
        $wanted = $method === 'HEAD' ? ['HEAD', 'GET'] : [$method];
        foreach ($wanted as $candidate) {
            foreach ($found as [$operation, $params]) {
                if ($operation->method === $candidate) {
                    return [$operation, $params];
                }
            }
        }

        return null;
    }

    /** @return list<string> */
    public function methods(string $path, ?string $owner = null): array
    {
        $methods = [];
        foreach ($this->candidates($path, $owner) as [$operation]) {
            $methods[] = $operation->method;
        }
        $methods = array_values(array_unique($methods));
        sort($methods);

        return $methods;
    }

    /** @return list<array{0: Operation, 1: array<string, string>}> */
    private function candidates(string $path, ?string $owner): array
    {
        if ($path === '' || mb_strlen($path, '8bit') > self::MAX_PATH_BYTES || ! mb_check_encoding($path, 'UTF-8')) {
            return [];
        }
        $found = [];
        foreach ($this->byId as $operation) {
            if ($owner !== null && $operation->owner !== $owner) {
                continue;
            }
            if (preg_match($operation->regex, $path, $match) !== 1) {
                continue;
            }
            $params = [];
            foreach ($operation->params as $name => $pattern) {
                $value = $match[$name] ?? null;
                if (! is_string($value) || $value === '' || preg_match('#'.str_replace('#', '\#', $pattern).'#D', $value) !== 1) {
                    continue 2;
                }
                $params[$name] = $value;
            }
            $found[] = [self::score($operation->path), $operation, $params];
        }
        usort($found, static fn (array $a, array $b): int => strcmp($b[0], $a[0]));

        return array_map(static fn (array $entry): array => [$entry[1], $entry[2]], $found);
    }

    private static function score(string $template): string
    {
        $score = '';
        foreach (explode('/', ltrim($template, '/')) as $segment) {
            $score .= str_starts_with($segment, '{') ? '0' : '1';
        }

        return $score;
    }

    /** @param array<string, string> $params */
    public static function build(Operation $operation, array $params): string
    {
        $path = $operation->path;
        foreach ($params as $name => $value) {
            $path = str_replace('{'.$name.'}', rawurlencode($value), $path);
        }

        return $path;
    }
}
