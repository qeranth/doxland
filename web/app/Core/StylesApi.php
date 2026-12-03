<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Json;
use App\View\NameStyles;
use InvalidArgumentException;

final readonly class StylesApi
{
    public function __construct(private CoreClient $core) {}

    /** @return array{colour: string|null, effect: string} */
    public function stored(Actor $actor): array
    {
        $response = $this->core->get('/account/style', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['colour', 'effect', 'shown', 'colours', 'effects', 'locked'], 'style');
        Json::bool($response->json, 'locked');
        foreach (['colours' => self::colours(), 'effects' => NameStyles::EFFECTS] as $key => $known) {
            foreach (Json::list($response->json, $key) as $value) {
                if (! is_string($value) || ! in_array($value, $known, true)) {
                    throw CoreUnavailable::malformed('style');
                }
            }
        }

        return [
            'colour' => Json::nullableEnum($response->json, 'colour', self::colours()),
            'effect' => Json::enum($response->json, 'effect', NameStyles::EFFECTS),
        ];
    }

    public function save(Actor $actor, ?string $colour, string $effect): CoreResponse
    {
        if (($colour !== null && ! in_array($colour, self::colours(), true)) || ! in_array($effect, NameStyles::EFFECTS, true)) {
            throw new InvalidArgumentException('Unknown name style.');
        }

        return $this->core->put('/account/style', ['colour' => $colour, 'effect' => $effect], $actor);
    }

    /**
     * @param  'rich'|'elite'|null  $rank
     * @param  array{colour: string|null, effect: string}  $stored
     * @return array{colour: string|null, effect: string, colours: list<string>, effects: list<string>, locked: bool}
     */
    public static function view(?string $rank, array $stored): array
    {
        $colours = array_values(NameStyles::colours($rank));
        $effects = array_values(NameStyles::effects($rank));
        $usable = NameStyles::allowed($rank, $stored['colour'], $stored['effect']);

        return [
            'colour' => $usable ? $stored['colour'] : null,
            'effect' => $usable ? $stored['effect'] : 'none',
            'colours' => $colours,
            'effects' => $effects,
            'locked' => $rank === null,
        ];
    }

    /** @return list<string> */
    public static function colours(): array
    {
        return [...NameStyles::COLOURS, ...array_keys(NameStyles::TWO_TONES)];
    }
}
