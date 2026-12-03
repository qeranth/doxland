<?php

declare(strict_types=1);

namespace App\Support\Logging;

use Monolog\Formatter\FormatterInterface;
use Monolog\LogRecord;
use Throwable;

final class JsonLineFormatter implements FormatterInterface
{
    public const ALLOWED = [
        'request_id', 'trace_id', 'span_id', 'method', 'route', 'status', 'duration_ms', 'actor',
        'outcome', 'event', 'kind', 'code', 'core_status', 'attempt', 'action', 'target_type',
        'error_kind', 'error_code', 'part', 'op', 'reason', 'field',
    ];

    private const MAX_VALUE = 200;

    public function format(LogRecord $record): string
    {
        $line = [
            'ts' => $record->datetime->setTimezone(new \DateTimeZone('UTC'))->format('Y-m-d\TH:i:s.v\Z'),
            'level' => self::level($record->level->getName()),
            'service' => 'web',
            'msg' => self::clean($record->message),
        ];

        $fields = array_merge($record->extra, $record->context);
        $exception = $fields['exception'] ?? null;
        if ($exception instanceof Throwable) {
            $line['msg'] = 'exception';
            $line['error_kind'] = $exception::class;
            $line['error_code'] = (string) $exception->getCode();
        }

        foreach (self::ALLOWED as $key) {
            if (isset($line[$key]) || ! array_key_exists($key, $fields)) {
                continue;
            }
            $value = $fields[$key];
            if (is_int($value) || is_bool($value) || is_float($value)) {
                $line[$key] = $value;
            } elseif (is_string($value)) {
                $line[$key] = self::clean($value);
            }
        }

        return json_encode($line, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE | JSON_PARTIAL_OUTPUT_ON_ERROR)."\n";
    }

    /**
     * @param  array<LogRecord>  $records
     */
    public function formatBatch(array $records): string
    {
        return implode('', array_map($this->format(...), $records));
    }

    private static function level(string $name): string
    {
        return match (mb_strtolower($name)) {
            'debug' => 'debug',
            'info', 'notice' => 'info',
            'warning' => 'warn',
            default => 'error',
        };
    }

    private static function clean(string $value): string
    {
        $value = preg_replace('/[\x00-\x1F\x7F]/', ' ', $value) ?? '';

        return mb_substr($value, 0, self::MAX_VALUE);
    }
}
