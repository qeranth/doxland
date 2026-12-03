@php
    $composeSend = ['send' => __('community.messages.send'), 'sending' => __('community.messages.sending'), 'sent' => __('community.messages.sent')];
@endphp
<form class="dm-compose js-only" data-dm-compose data-sending="{{ __('community.messages.sending') }}" data-sent="{{ __('community.messages.sent') }}" data-not-sent="{{ __('community.messages.not_sent') }}" data-retry="{{ __('community.messages.retry') }}" data-delete="{{ __('community.messages.delete_one') }}" data-queued="{{ __('community.messages.queued', ['name' => $composeQueued ?? '']) }}" data-photo-failed="{{ __('community.messages.photo_failed') }}" data-photo-remove="{{ __('community.messages.photo_remove') }}" data-left="{{ trans_choice('community.messages.left', 2, ['count' => ':count']) }}" data-left-single="{{ trans_choice('community.messages.left', 1, ['count' => ':count']) }}">
@foreach ($composeLines as $composeKey => $composeText)
<p class="meta dm-line" role="status" @if ($composeKey === 'photos_later') id="dm-photos-later" @endif data-dm-line="{{ $composeKey }}" @unless (in_array($composeKey, $composeShown ?? [], true)) hidden @endunless>{{ $composeText }}@if ($composeKey === 'device_removed') <button type="button" class="linkish nowrap" data-dm-setup>[&nbsp;{{ __('community.messages.setup_device') }}&nbsp;]</button>@elseif ($composeKey === 'devices_full') <a class="nowrap" href="{{ url('/account/messages') }}">[&nbsp;{{ __('community.messages.manage_devices') }}&nbsp;]</a>@endif</p>
@endforeach
<ul class="ph-tiles dm-tiles" aria-label="{{ __('public.photos.title') }}" data-dm-tiles></ul>
<div class="dm-row">
<input type="file" class="sr-only" accept="image/jpeg,image/png,image/webp,image/gif" multiple tabindex="-1" data-dm-photos-input>
<button type="button" class="btn dm-add" aria-label="{{ __('community.messages.photos_add') }}" data-dm-photos disabled @unless ($composePhotos) aria-describedby="dm-photos-later" @endunless><span class="bk" aria-hidden="true">[&nbsp;</span><span aria-hidden="true">+</span><span class="bk" aria-hidden="true">&nbsp;]</span></button>
<label for="dm-text" class="sr-only">{{ $composeField }}</label>
<textarea id="dm-text" class="dm-field" rows="1" maxlength="4000" dir="auto" autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false" placeholder="{{ $composeField }}" data-dm-text></textarea>
<button type="submit" class="btn primary dm-send" data-dm-send disabled><span class="w-set">@foreach ($composeSend as $composeState => $composeLabel)<span data-send-label="{{ $composeState }}" @if ($composeState !== 'send') aria-hidden="true" @endif><span class="bk" aria-hidden="true">[&nbsp;</span>{{ $composeLabel }}<span class="bk" aria-hidden="true">&nbsp;]</span></span>@endforeach</span></button>
</div>
<p class="dm-foot"><span class="status" data-dm-status role="status" aria-live="polite"></span><span class="meta" data-dm-left aria-live="polite" hidden></span></p>
</form>
