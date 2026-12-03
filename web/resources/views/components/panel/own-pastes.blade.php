@props(['pastes', 'label'])
@use('App\View\Format')
@use('App\View\When')
@php
    $locked = array_filter($pastes, static fn ($paste): bool => $paste->encrypted && $paste->status !== 'deleted');
@endphp
@if ($locked !== [])
<div class="acct-keyring" data-keyring-locked hidden>
<p class="notice notice-info">[*] {{ __('account.pastes.keyring_locked') }} <button type="button" class="linkish" data-keyring-unlock>[&nbsp;{{ __('account.pastes.keyring_unlock') }}&nbsp;]</button></p>
</div>
@endif
<ol class="acct-plist" aria-label="{{ $label }}">
@foreach ($pastes as $paste)
@php
    $who = in_array($paste->visibility, ['public', 'unlisted', 'private', 'crew'], true) ? $paste->visibility : 'private';
    $gone = $paste->status === 'deleted';
@endphp
<li @if ($paste->encrypted && ! $gone) data-vault-paste="{{ $paste->id }}" @if (is_string($paste->vaultEntry ?? null)) data-vault-entry="{{ $paste->vaultEntry }}" @endif @if (is_string($paste->e2eRoot ?? null)) data-e2e-root="{{ $paste->e2eRoot }}" @endif @endif>
<p class="acct-ptitle">@if ($gone)<span class="meta">@if ($paste->encrypted){{ __('account.pastes.locked') }}@else<bdi dir="auto">{{ Format::title($paste) === '' ? __('account.pastes.untitled') : Format::title($paste) }}</bdi>@endif</span>@else<a href="{{ route('paste.show', ['id' => $paste->id]) }}">@if ($paste->encrypted)<span data-vault-title>{{ __('account.pastes.encrypted_title') }}</span>@elseif (Format::title($paste) === '')<span class="meta">{{ __('account.pastes.untitled') }}</span>@else<bdi dir="auto">{{ Format::title($paste) }}</bdi>@endif</a>@endif</p>
<p class="acct-pmeta"><span>{{ __('account.pastes.who.'.$who) }}</span> · {{ When::html($paste->createdAt) }}@if (! $paste->encrypted) · {{ trans_choice('account.pastes.lines', $paste->lineCount, ['count' => Format::number($paste->lineCount)]) }}@endif
@if ($paste->burnAfterRead) · <span>{{ __('account.pastes.burn') }}</span>@endif
@if ($paste->viewsLeft !== null && ! $paste->burnAfterRead) · <span>{{ trans_choice('account.pastes.views_left', $paste->viewsLeft, ['count' => Format::number($paste->viewsLeft)]) }}</span>@endif
@if (in_array($paste->status, ['hidden', 'removed', 'deleted'], true)) · <span class="tag-danger">{{ __('account.pastes.states.'.$paste->status) }}</span>@endif
</p>
@if (in_array($paste->status, ['hidden', 'removed'], true))
<p class="acct-pact"><a href="{{ route('paste.appeal', ['id' => $paste->id]) }}">[&nbsp;{{ __('account.pastes.appeal') }}&nbsp;]</a></p>
@endif
</li>
@endforeach
</ol>
