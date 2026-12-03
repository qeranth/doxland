@php($userName = is_string($userId ?? null) ? ($names[$userId] ?? null) : null)
@if ($userName !== null)<x-name :name="$userName" context="admin" />@elseif (is_string($userId ?? null))<code title="{{ $userId }}">{{ mb_substr($userId, 0, 8) }}…</code>@else<span class="meta">-</span>@endif
