@use('App\View\CodeTable')
@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('admin.flags.detail').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $open = $flag->status === 'open';
    $pasteAlive = $paste !== null && $paste->status !== 'deleted';
    $choices = array_merge(
        $pasteAlive && $paste->status === 'active' ? ['hide' => ['admin.decide.warning_right_hide', 'admin.decide.hide_hint']] : [],
        $pasteAlive && $paste->status !== 'removed' ? ['remove' => ['admin.decide.warning_right_remove', 'admin.decide.remove_hint']] : [],
        ['right' => ['admin.decide.warning_right', 'admin.decide.warning_right_hint'], 'wrong' => ['admin.decide.warning_wrong', 'admin.decide.warning_wrong_hint']],
    );
    $chosen = old('decision');
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'flags'])
<h3>{{ __('admin.flags.detail') }} <span class="meta">· @include('admin.partials.severity', ['severity' => $flag->severity]) {{ __('admin.flags.types.'.$flag->flagType) }} · {{ When::html($flag->createdAt) }}</span></h3>
<p class="adm-summary">@if ($paste !== null)<a href="{{ route('admin.pastes.show', ['id' => $paste->id]) }}"><bdi dir="auto">{{ Format::title($paste) === '' ? __('community.inbox.untitled') : Format::title($paste) }}</bdi></a> · @if ($paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" context="admin" />@else{{ __('admin.common.anonymous') }}@endif · {{ __('public.visibility.'.$paste->visibility) }} · {{ trans_choice('admin.pastes.line_count', $paste->lineCount, ['count' => Format::number($paste->lineCount)]) }} · @include('admin.partials.paste-status', ['status' => $paste->status])@if ($pasteAlive) <a href="{{ route('paste.show', ['id' => $paste->id]) }}">[&nbsp;{{ __('admin.decide.open_paste') }}&nbsp;]</a>@endif @else<span class="meta">{{ __('admin.common.paste_gone') }}</span>@endif</p>
<p class="adm-quote"><bdi>{{ $flag->summary }}</bdi></p>
<p class="hint">{{ __('admin.flags.review_only') }}</p>
<h3>{{ __('admin.flags.evidence') }}</h3>
@if ($flag->evidence === [])
<p class="meta">{{ __('admin.flags.no_evidence') }}</p>
@else
<x-table :caption="__('admin.flags.evidence')" class="kv evidence">
<tbody>
@foreach ($flag->evidence as $item)
<tr>
<th scope="row">@if ($item->line !== null){{ __('admin.flags.line', ['line' => Format::number($item->line)]) }}@elseif ($item->count !== null){{ trans_choice('admin.flags.count', $item->count, ['count' => Format::number($item->count)]) }}@else<span class="meta">-</span>@endif</th>
<td dir="ltr"><code>{{ CodeTable::inline($item->text) }}</code></td>
</tr>
@endforeach
</tbody>
</x-table>
@endif
@if (($preview ?? null) !== null && $preview->content !== null)
<h3>{{ __('admin.decide.preview') }}</h3>
<p class="hint">{{ __('admin.decide.preview_hint') }}</p>
<div class="code adm-preview" dir="ltr" tabindex="0" role="region" aria-label="{{ __('admin.decide.preview') }}">{{ CodeTable::render($preview->content) }}</div>
@endif
@if ($open)
<form method="post" action="{{ route('admin.flags.resolve', ['uuid' => $flag->id]) }}" class="pform adm-decide">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<fieldset class="adm-choices">
<legend><h3>{{ __('admin.decide.title') }}</h3></legend>
@foreach ($choices as $value => [$label, $hint])
<label class="adm-choice"><input type="radio" name="decision" value="{{ $value }}" required @checked($chosen === $value)><span><span class="adm-choice-name">{{ __($label) }}</span><span class="meta adm-choice-hint">{{ __($hint) }}</span></span></label>
@endforeach
<x-field-error :messages="$errors->get('decision')" />
</fieldset>
<div class="fields">
<label for="decide-note">{{ __('admin.decide.note') }}</label>
<div class="ctl">
<input type="text" id="decide-note" name="note" maxlength="500" autocomplete="off" aria-describedby="decide-note-hint" value="{{ old('note') }}">
<span class="hint" id="decide-note-hint">{{ __('admin.decide.note_hint') }}</span>
</div>
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.decide.checked') }}</label></div>
<div class="after acts"><x-button primary>{{ __('admin.decide.submit') }}</x-button></div>
</div>
</form>
@else
<p class="adm-closed">{{ __('admin.flags.columns.status') }}: <span>{{ __('admin.flags.statuses.'.$flag->status) }}</span>@if ($flag->resolvedAt !== null) <span class="meta">· {{ When::html($flag->resolvedAt) }}</span>@endif @if (($flag->resolutionNote ?? '') !== '')<span class="meta">· <bdi>{{ $flag->resolutionNote }}</bdi></span>@endif</p>
@endif
<details class="more adm-props">
<summary>[&nbsp;{{ __('admin.pastes.properties') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<x-table :caption="__('admin.flags.detail')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.flags.columns.detector') }}</th><td><code>{{ $flag->detector }}</code></td></tr>
<tr><th scope="row">{{ __('admin.flags.columns.blob') }}</th><td><code class="clip" dir="ltr" title="{{ $flag->blobHash }}">{{ $flag->blobHash }}</code></td></tr>
<tr><th scope="row">{{ __('admin.flags.columns.revisions') }}</th><td>@include('admin.partials.flag-revisions', ['flag' => $flag])@if (count($flag->revisions) > 1 || ($paste !== null && $flag->revisions !== [] && ! in_array($paste->revision, $flag->revisions, true))) <span class="meta">{{ __('admin.flags.revisions_hint') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.flags.columns.flag') }}</th><td><code class="id">{{ $flag->id }}</code></td></tr>
</tbody>
</x-table>
</div>
</details>
<p class="actions"><a href="{{ route($open ? 'admin.flags' : 'admin.flags.status', $open ? [] : ['status' => $flag->status]) }}">[&nbsp;{{ __('admin.flags.back.'.$flag->status) }}&nbsp;]</a></p>
</div>
@endsection
