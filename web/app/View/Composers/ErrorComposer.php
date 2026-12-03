<?php

declare(strict_types=1);

namespace App\View\Composers;

use App\Core\CoreFailure;
use App\View\AsciiDigits;
use App\View\ErrorArt;
use App\View\Text;
use DateTimeImmutable;
use DateTimeZone;
use Illuminate\Translation\Translator;
use Illuminate\View\View;
use Symfony\Component\HttpKernel\Exception\HttpExceptionInterface;

final class ErrorComposer
{
    public const KNOWN = [400, 403, 404, 405, 409, 410, 413, 419, 422, 429, 451, 500, 503];

    public const MAX_RETRY_AFTER = 86_400;

    public const DEFAULT_RETRY_AFTER = 60;

    private const MAX_HEADER_BYTES = 64;

    private const HTTP_DATE = 'D, d M Y H:i:s \G\M\T';

    public function __construct(private readonly Translator $translator) {}

    public function compose(View $view): void
    {
        $data = $view->getData();
        $exception = $data['exception'] ?? null;
        $status = self::status($exception);
        $retryAfter = self::retryAfter($exception, time());
        $serviceCode = isset($data['errorCode']) && is_string($data['errorCode']) ? $data['errorCode'] : null;
        $code = $exception instanceof CoreFailure ? $exception->coreCode : $serviceCode;
        $reason = $exception instanceof CoreFailure ? $exception->reason : null;
        $key = in_array($status, self::KNOWN, true) ? (string) $status : ($status >= 500 ? '5xx' : '4xx');

        $text = $this->line('common.errors.'.$key.'.text', $retryAfter);
        if ($status === 410 && $code === 'crew_gone') {
            $text = $this->line($reason === 'hidden' ? 'public.crew.hidden' : 'public.crew.removed', $retryAfter);
        } elseif ($status === 410 && $reason !== null && $this->known('common.errors.gone.'.$reason)) {
            $text = $this->line('common.errors.gone.'.$reason, $retryAfter);
        } elseif ($code !== null && $this->known('common.errors.codes.'.$code)) {
            $text = $this->line('common.errors.codes.'.$code, $retryAfter);
        }

        $view->with([
            'compactHeader' => false,
            'ways' => self::ways($data['ways'] ?? null, $status),
            'errorAppeal' => $status === 410 && $reason === 'removed' && request()->hasSession() && auth()->check() ? url('/account/pastes') : null,
            'errorStatus' => $status,
            'errorFigure' => AsciiDigits::render((string) $status),
            'errorArt' => ErrorArt::for($status),
            'errorTitle' => $this->line('common.errors.'.$key.'.title', $retryAfter),
            'errorText' => $text,
        ]);
    }

    /** @return list<array{label: string, url: string}> */
    public static function ways(mixed $given, int $status): array
    {
        if (is_array($given) && array_is_list($given) && $given !== []) {
            $ways = [];
            foreach ($given as $way) {
                if (is_array($way) && is_string($way['label'] ?? null) && is_string($way['url'] ?? null)) {
                    $ways[] = ['label' => $way['label'], 'url' => $way['url']];
                }
            }
            if ($ways !== []) {
                return $ways;
            }
        }
        $home = ['label' => Text::get('common.errors.home'), 'url' => url('/')];
        $request = request();

        return match (true) {
            $status === 429 => [$home],
            $status >= 500 => $request->isMethod('GET')
                ? [['label' => Text::get('common.errors.retry'), 'url' => $request->url()], $home]
                : [$home],
            $status === 410 => [$home, ['label' => Text::get('common.nav.browse'), 'url' => url('/browse')]],
            default => [$home, ['label' => Text::get('common.nav.new'), 'url' => url('/new')], ['label' => Text::get('common.nav.search'), 'url' => url('/search')]],
        };
    }

    public static function status(mixed $exception): int
    {
        $status = $exception instanceof HttpExceptionInterface ? $exception->getStatusCode() : 500;

        return $status >= 400 && $status <= 599 ? $status : 500;
    }

    public static function retryAfter(mixed $exception, int $now): ?int
    {
        if ($exception instanceof CoreFailure && $exception->retryAfter !== null) {
            return self::clamp($exception->retryAfter);
        }
        if (! $exception instanceof HttpExceptionInterface) {
            return null;
        }
        $header = null;
        foreach ($exception->getHeaders() as $name => $value) {
            if (is_string($name) && strcasecmp($name, 'Retry-After') === 0) {
                $header = is_array($value) ? (array_values($value)[0] ?? null) : $value;
                break;
            }
        }

        return self::parseRetryAfter($header, $now);
    }

    public static function parseRetryAfter(mixed $header, int $now): ?int
    {
        if (is_int($header)) {
            return $header >= 0 ? self::clamp($header) : null;
        }
        if (! is_string($header)) {
            return null;
        }
        $header = trim($header);
        if ($header === '' || mb_strlen($header, '8bit') > self::MAX_HEADER_BYTES) {
            return null;
        }
        if (ctype_digit($header)) {
            return mb_strlen($header, '8bit') > 9 ? self::MAX_RETRY_AFTER : self::clamp((int) $header);
        }
        $date = DateTimeImmutable::createFromFormat('!'.self::HTTP_DATE, $header, new DateTimeZone('UTC'));
        if ($date === false || $date->format(self::HTTP_DATE) !== $header) {
            return null;
        }

        return self::clamp(max(0, $date->getTimestamp() - $now));
    }

    private static function clamp(int $seconds): int
    {
        return max(0, min(self::MAX_RETRY_AFTER, $seconds));
    }

    private function known(string $key): bool
    {
        return is_string($this->translator->get($key)) && $this->translator->has($key);
    }

    private function line(string $key, ?int $retryAfter): string
    {
        $line = $this->translator->get($key, ['seconds' => $retryAfter ?? self::DEFAULT_RETRY_AFTER]);

        return is_string($line) ? $line : $key;
    }
}
