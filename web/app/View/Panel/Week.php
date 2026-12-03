<?php

declare(strict_types=1);

namespace App\View\Panel;

use App\Support\I18n\Formatter;
use App\View\Text;
use Carbon\CarbonImmutable;

final readonly class Week
{
    public const PATTERN = '/\A(20[0-9]{2})-w(0[1-9]|[1-4][0-9]|5[0-3])\z/';

    private function __construct(public int $year, public int $number, public CarbonImmutable $start) {}

    public static function parse(string $key): ?self
    {
        if (preg_match(self::PATTERN, $key, $match) !== 1) {
            return null;
        }
        $year = (int) $match[1];
        $number = (int) $match[2];
        $start = CarbonImmutable::create($year, 1, 4, 0, 0, 0, 'UTC');
        if ($start === null) {
            return null;
        }
        $start = $start->startOfWeek(CarbonImmutable::MONDAY)->addWeeks($number - 1);
        if ($start->isoWeekYear() !== $year || $start->isoWeek() !== $number) {
            return null;
        }

        return new self($year, $number, $start);
    }

    public static function of(CarbonImmutable $time): self
    {
        $utc = $time->utc();

        return new self((int) $utc->format('o'), (int) $utc->format('W'), $utc->startOfWeek(CarbonImmutable::MONDAY)->startOfDay());
    }

    public function key(): string
    {
        return sprintf('%04d-w%02d', $this->year, $this->number);
    }

    public function previous(): self
    {
        return self::of($this->start->subWeek());
    }

    public function next(): self
    {
        return self::of($this->start->addWeek());
    }

    public function startsAfter(CarbonImmutable $time): bool
    {
        return $this->start->greaterThan($time);
    }

    public function range(): string
    {
        $locale = app()->getLocale();

        return Text::get('community.best.range', [
            'from' => Formatter::compactDate($this->start, $locale),
            'to' => Formatter::compactDate($this->start->addDays(6), $locale),
        ]);
    }

    public function label(): string
    {
        return Text::get('community.contest.week', ['week' => Formatter::number($this->number, app()->getLocale())]);
    }
}
