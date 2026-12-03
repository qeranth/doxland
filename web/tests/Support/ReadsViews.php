<?php

declare(strict_types=1);

namespace Tests\Support;

use App\Core\Data\UserRef;
use Illuminate\Support\HtmlString;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;

trait ReadsViews
{
    /**
     * @param  TestResponse<Response>  $response
     * @return array<array-key, mixed>
     */
    protected function viewArray(TestResponse $response, string $key): array
    {
        $value = $response->viewData($key);
        $this->assertIsArray($value);

        return $value;
    }

    /**
     * @template T of object
     *
     * @param  TestResponse<Response>  $response
     * @param  class-string<T>  $class
     * @return T
     */
    protected function viewObject(TestResponse $response, string $key, string $class): object
    {
        $value = $response->viewData($key);
        $this->assertInstanceOf($class, $value);

        return $value;
    }

    protected static function dig(mixed $value, string|int ...$path): mixed
    {
        foreach ($path as $key) {
            self::assertIsArray($value);
            self::assertArrayHasKey($key, $value);
            $value = $value[$key];
        }

        return $value;
    }

    protected static function text(mixed $value): string
    {
        self::assertIsString($value);

        return $value;
    }

    /** @return list<string> */
    protected static function usernames(mixed $users): array
    {
        self::assertIsArray($users);
        $names = [];
        foreach ($users as $user) {
            self::assertInstanceOf(UserRef::class, $user);
            $names[] = $user->username;
        }

        return $names;
    }

    /** @param TestResponse<Response> $response */
    protected function viewText(TestResponse $response, string $key): string
    {
        $value = $response->viewData($key);
        if ($value instanceof HtmlString) {
            return $value->toHtml();
        }
        $this->assertIsString($value);

        return $value;
    }

    /**
     * @param  TestResponse<Response>  $response
     * @return list<string>
     */
    protected function fieldError(TestResponse $response, string $field): array
    {
        $errors = $this->viewArray($response, 'fieldErrors');
        $codes = $errors[$field] ?? null;
        $this->assertIsArray($codes);

        return array_values(array_filter($codes, is_string(...)));
    }
}
