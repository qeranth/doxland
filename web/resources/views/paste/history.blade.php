@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')
@php
    $rawable = $paste->status === 'active' && $paste->visibility === 'public' && ! $paste->hasPassword && ! $paste->encrypted && ! $paste->isEphemeral();
    $live = [];
    foreach ($revisions as $revision) {
        if ($revision->removed === null) {
            $live[] = $revision->revision;
        }
    }
    sort($live);
    $previous = static function (int $number) use ($live): ?int {
        $found = null;
        foreach ($live as $candidate) {
            if ($candidate < $number) {
                $found = $candidate;
            }
        }

        return $found;
    };
    $historyTitle = $paste->encrypted ? __('public.e2e.untitled_wait') : Format::title($paste);
@endphp

@section('title', __('public.history.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'paste-view')

@section('content')
<h2>{{ __('public.history.title') }}</h2>
<p class="share-title"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment>@if ($paste->encrypted)<bdi data-e2e-title>{{ $historyTitle }}</bdi>@else<bdi>{{ $historyTitle }}</bdi>@endif</a></p>
@if ($revisions === [])
<x-empty :text="__('public.history.empty')" />
@else
<ol class="versions" reversed>
@foreach ($revisions as $revision)
@php
    $number = $revision->revision;
    $gone = $revision->removed !== null;
    $before = $gone ? null : $previous($number);
@endphp
<li>
<p class="v-line"><span class="v-num">{{ __('public.history.version', ['number' => Format::number($number)]) }}</span>@if ($revision->current) · {{ __('public.history.current') }}@endif · <x-when :at="$revision->createdAt" />@if ($gone) · <span class="removed-note">{{ __('public.history.removed_by.'.($revision->removed->by === 'staff' ? 'staff' : 'owner'), ['when' => When::relative($revision->removed->at)]) }}</span>@elseif (! $paste->encrypted && $revision->message !== '') · <bdi class="v-note" dir="auto">"{{ $revision->message }}"</bdi>@endif</p>
@unless ($gone)
<div class="row-acts">
<a href="{{ $revision->current ? route('paste.show', ['id' => $paste->id]) : route('paste.revision', ['id' => $paste->id, 'n' => $number]) }}" data-keep-fragment>[&nbsp;{{ __('public.history.view') }}&nbsp;]</a>
@if ($before !== null)
<a href="{{ route('paste.diff', ['id' => $paste->id, 'a' => $before, 'b' => $number]) }}" data-keep-fragment>[&nbsp;{{ __('public.history.diff', ['number' => Format::number($before)]) }}&nbsp;]</a>
@endif
@if ($rawable)
<a href="{{ url('/raw/'.$paste->id.'/rev/'.$number) }}">[&nbsp;{{ __('public.actions.raw') }}&nbsp;]</a>
@endif
@if ($viewer->isOwner && ! $revision->current)
<form method="post" action="{{ route('paste.revision.remove', ['id' => $paste->id, 'n' => $number]) }}" data-keep-fragment>@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('public.history.remove_confirm', ['revision' => Format::number($number)]) }}">[&nbsp;{{ __('public.history.remove') }}&nbsp;]</button></form>
@endif
</div>
@endunless
</li>
@endforeach
</ol>
<p class="hint">{{ $viewer->isOwner ? __('public.history.hint_owner') : __('public.history.hint') }}</p>
@endif
@endsection
