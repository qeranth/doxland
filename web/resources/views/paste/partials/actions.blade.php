@use('App\Support\SiteUrl')
@php
    $actKeep = $paste->encrypted;
    $actE2eMode = $paste->encrypted && $paste->e2e !== null ? $paste->e2e->mode : null;
    $actKeyInLink = $paste->encrypted && $actE2eMode !== 'passphrase';
    $actShareUrl = SiteUrl::paste($paste->id);
    $actRowDownload = in_array('download', $actions->row, true);
    $actCodePrefs = [
        'wrap' => ['wrap' => ! $codePrefs->wrap, 'numbers' => $codePrefs->numbers, 'pressed' => $codePrefs->wrap, 'label' => 'public.code.wrap'],
        'numbers' => ['wrap' => $codePrefs->wrap, 'numbers' => ! $codePrefs->numbers, 'pressed' => $codePrefs->numbers, 'label' => 'public.code.numbers'],
    ];
    $actToggleUrl = match (true) {
        $actions->toggle === 'text' && $paste->display === 'code' => route('paste.as', ['id' => $paste->id, 'view' => 'text']),
        $actions->toggle === 'text' => route('paste.show', ['id' => $paste->id]),
        $paste->display === 'code' => route('paste.show', ['id' => $paste->id]),
        default => route('paste.as', ['id' => $paste->id, 'view' => 'code']),
    };
    $actLabel = static fn (string $text): string => '<span class="bk" aria-hidden="true">[&nbsp;</span>'.e($text).'<span class="bk" aria-hidden="true">&nbsp;]</span>';
@endphp
<div @class(['actions', 'paste-actions', 'top' => $top]) role="group" aria-label="{{ $top ? __('public.actions.label_top') : __('public.actions.label') }}">
@foreach ($actions->row as $actItem)
@switch($actItem)
@case('copy')
@if ($paste->encrypted || ($copyText ?? null) !== null)
<button type="button" class="linkish js-only" data-copy="{{ $paste->encrypted ? '#e2e-doc' : '#paste-text' }}" data-copy-toast="text" @if ($paste->encrypted) hidden @endif><span class="w-set"><span data-label="copy">{!! $actLabel(__('public.actions.copy')) !!}</span><span data-label="copied" aria-hidden="true">{!! $actLabel(__('common.feedback.copied')) !!}</span></span></button>
@endif
@break
@case('share')
<a class="wide-only" href="{{ route('paste.qr', ['id' => $paste->id]) }}" data-share data-share-url="{{ $actShareUrl }}" @if ($actKeep) data-keep-fragment @endif>{!! $actLabel(__('public.actions.share')) !!}</a>
<x-menu :label="__('public.actions.share_menu')" class="phone-only share-menu">
<li><a href="{{ route('paste.qr', ['id' => $paste->id]) }}" data-share data-share-url="{{ $actShareUrl }}" @if ($actKeep) data-keep-fragment @endif>{{ __('public.actions.share_link') }}</a></li>
@if ($paste->encrypted)
<li><button type="button" class="linkish" data-share-copy="key" hidden><span class="w-set"><span data-label="copy">{{ $actKeyInLink ? __('public.actions.copy_link_key') : __('public.actions.copy_link') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span>@if ($actKeyInLink)<span class="sub">{{ __('public.e2e.link_warning') }}</span>@endif</button></li>
@if ($actE2eMode !== null)
<li><button type="button" class="linkish" data-share-copy="version" hidden><span class="w-set"><span data-label="copy">{{ __('public.actions.version_link') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span></button></li>
<li><button type="button" class="linkish" data-share-hide-key hidden>{{ __('public.actions.hide_key') }}</button></li>
@endif
@else
<li><button type="button" class="linkish js-only" data-share-copy="link" data-share-url="{{ $actShareUrl }}"><span class="w-set"><span data-label="copy">{{ __('public.actions.copy_link') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span></button></li>
@endif
<li><a href="{{ route('paste.qr', ['id' => $paste->id]) }}" @if ($actKeep) data-keep-fragment @endif>{{ __('public.actions.qr') }}</a></li>
</x-menu>
@break
@case('download')
@if ($paste->encrypted)
<a class="wide-only" data-download-local download="{{ $paste->id }}.txt" hidden>{!! $actLabel(__('public.actions.download')) !!}</a>
@else
<a class="wide-only" href="{{ route('paste.download', ['id' => $paste->id]) }}">{!! $actLabel(__('public.actions.download')) !!}</a>
@endif
@break
@case('edit')
<a href="{{ route('paste.edit', ['id' => $paste->id]) }}" @if ($actKeep) data-keep-fragment @endif>{!! $actLabel(__('public.actions.edit')) !!}</a>
@break
@endswitch
@endforeach
@if ($actions->menu !== [] || $actions->last !== [] || $actRowDownload)
<x-menu :label="__('common.menu.more')" :hint="__('public.actions.more_hint')" class="more-menu">
@if ($actRowDownload)
@if ($paste->encrypted)
<li class="phone-only"><a data-download-local download="{{ $paste->id }}.txt" hidden>{{ __('public.actions.download') }}</a></li>
@else
<li class="phone-only"><a href="{{ route('paste.download', ['id' => $paste->id]) }}">{{ __('public.actions.download') }}</a></li>
@endif
@endif
@foreach ($actions->menu as $actItem)
@switch($actItem)
@case('raw')
<li><a href="{{ url('/raw/'.$paste->id) }}">{{ __('public.actions.raw') }}<span class="sub">{{ __('public.actions.raw_hint') }}</span></a></li>
@break
@case('download')
@if ($paste->encrypted)
<li><a data-download-local download="{{ $paste->id }}.txt" hidden>{{ __('public.actions.download') }}</a></li>
@else
<li><a href="{{ route('paste.download', ['id' => $paste->id]) }}">{{ __('public.actions.download') }}</a></li>
@endif
@break
@case('fork')
<li><form method="post" action="{{ route('paste.fork', ['id' => $paste->id]) }}" @if ($actKeep) data-keep-fragment @endif>@csrf<input type="hidden" name="revision" value="{{ $paste->revision }}"><button type="submit" class="linkish">{{ __('public.actions.fork') }}</button></form></li>
@break
@case('toggle')
<li><a href="{{ $actToggleUrl }}" @if ($actKeep) data-keep-fragment @endif @if ($paste->encrypted && $actions->toggle === 'code') data-e2e-code-only hidden @endif>{{ $actions->toggle === 'code' ? __('public.actions.code_view') : __('public.actions.text_view') }}</a></li>
@break
@case('wrap')
@case('numbers')
<li><form method="post" action="{{ route('prefs.code') }}" data-code-prefs="{{ $actItem }}" @if ($actKeep) data-keep-fragment @endif>@csrf<input type="hidden" name="wrap" value="{{ $actCodePrefs[$actItem]['wrap'] ? '1' : '0' }}"><input type="hidden" name="numbers" value="{{ $actCodePrefs[$actItem]['numbers'] ? '1' : '0' }}"><input type="hidden" name="return_to" value="{{ request()->getPathInfo() }}"><button type="submit" class="linkish" aria-pressed="{{ $actCodePrefs[$actItem]['pressed'] ? 'true' : 'false' }}">{{ __($actCodePrefs[$actItem]['label']) }}</button></form></li>
@break
@case('history')
<li><a href="{{ route('paste.history', ['id' => $paste->id]) }}" @if ($actKeep) data-keep-fragment @endif>{{ __('public.actions.history') }}</a></li>
@break
@case('save')
<li data-swap>
<form method="post" action="{{ route('paste.bookmark', ['id' => $paste->id]) }}" data-toast="saved" @if ($actKeep) data-keep-fragment @endif @if ($viewer->bookmarked) hidden @endif>@csrf<button type="submit" class="linkish">{{ __('public.actions.bookmark') }}</button></form>
<form method="post" action="{{ route('paste.unbookmark', ['id' => $paste->id]) }}" data-toast="unsaved" @if ($actKeep) data-keep-fragment @endif @unless ($viewer->bookmarked) hidden @endunless>@csrf<button type="submit" class="linkish" aria-pressed="true">{{ __('public.actions.unbookmark') }}</button></form>
</li>
@break
@case('collect')
<li><a href="{{ route('paste.collect', ['id' => $paste->id]) }}">{{ __('public.actions.collect') }}</a></li>
@break
@case('about')
<li><a href="#about" data-about-open>{{ __('public.actions.about') }}</a></li>
@break
@case('moderate')
<li><a href="{{ url('/admin/pastes/'.$paste->id) }}">{{ __('public.actions.moderate') }}</a></li>
@break
@endswitch
@endforeach
@if (($canKeep ?? false) === true && $paste->encrypted && $viewer->isOwner)
<li><button type="button" class="linkish" data-vault-keep hidden>{{ __('public.actions.keep') }}</button></li>
@endif
@if ($actions->last !== [])
<li class="sep" role="separator"></li>
@foreach ($actions->last as $actItem)
@if ($actItem === 'report')
<li><a href="{{ route('paste.report', ['id' => $paste->id]) }}" @if ($actKeep) data-keep-fragment @endif>{{ __('public.actions.report') }}</a></li>
@else
<li><a class="danger" href="{{ route('paste.delete', ['id' => $paste->id]) }}" @if ($actKeep) data-keep-fragment @endif>{{ __('public.actions.delete') }}</a></li>
@endif
@endforeach
@endif
@if ($paste->encrypted)
<li class="phone-only"><a href="{{ route('verify') }}">{{ __('public.actions.verify') }}<span class="sub">{{ __('public.e2e.verify_hint') }}</span></a></li>
@endif
</x-menu>
@endif
</div>
