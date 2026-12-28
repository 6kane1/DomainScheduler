// The living light of domainos.dev for Direct3D 11 (Toolbox, Domain OS Setup, Domain Timings).
// The same light on the processor, for the small tray window and the lab pictures: light_cpu.h.
// Two passes: the light goes into a texture of a third of the window (one ninth of the pixels), then the texture is
// stretched over the window. Only Step() + Paint() cost anything; Draw() alone reuses the last light.
#pragma once
#include <d3d11.h>
#include <d3dcompiler.h>
#include <algorithm>
#include <cmath>

class Light {
public:
	bool Init(ID3D11Device* dev)
	{
		static const char src[] = R"(cbuffer C:register(b0){float2 R,M;float T,L,E,X;};Texture2D S:register(t0);SamplerState B:register(s0);
float4 vs(uint i:SV_VertexID):SV_Position{return float4(i==2?3:-1,i==1?3:-1,0,1);}
float h(float2 p){return frac(sin(dot(p,float2(12.9898,78.233)))*43758.5453);}
float n(float2 p){float2 i=floor(p),f=p-i;f=f*f*f*(f*(f*6-15)+10);return lerp(lerp(h(i),h(i+float2(1,0)),f.x),lerp(h(i+float2(0,1)),h(i+float2(1,1)),f.x),f.y);}
float4 light(float4 c:SV_Position):SV_Target{float2 u=float2(c.x/R.x,1-c.y/R.y),k=float2(R.x/R.y,1),p=(u-.5)*k,m=(M-.5)*k;float t=T*.045,d=length(p-m);
float2 q=float2(n(p*1.1+float2(t,-t*.6)),n(p*1.1+float2(-t*.5,t*.8)+7.3)),w=float2(n(p*1.5+q*1.9+t),n(p*1.3-q*1.6-t*.7+3.1));
float a=(p.x*.9+p.y*1.5)*2.1+w.x*6.2+q.y*2.6+T*.07+.55*exp(-d*d*7),y=pow(max(.5+.5*sin(a),1e-5),3.2)*(.72+.28*sin(a*.37+1)),v=sin(a)*.5+.5;
float3 s=.5+.5*cos(6.28318*(v*1.15+p.x*.3-p.y*.12+t*1.4+float3(0,.333,.667)));s=lerp(s,s*s*(3-2*s),.6);
float g=E*smoothstep(.5,.8,u.y)*(1-smoothstep(.86,.95,u.y))*smoothstep(.27,.42,u.x);
float3 o=.028+s*smoothstep(.03,.3,y)*(.3+y*.7)*lerp(L,1,g);o=o/(1+max(0,o-.55)*1.6);return float4(sqrt(saturate(o)),1);}
float4 full(float4 c:SV_Position):SV_Target{float3 o=S.Sample(B,c.xy/R).rgb;return float4(saturate(o*o+(h(c.xy)-.5)*.006),1);})";
		dev_ = dev;
		ID3DBlob *v = nullptr, *a = nullptr, *b = nullptr;
		bool ok = SUCCEEDED(D3DCompile(src, sizeof src - 1, nullptr, nullptr, nullptr, "vs", "vs_4_0", 0, 0, &v, nullptr)) &&
			SUCCEEDED(D3DCompile(src, sizeof src - 1, nullptr, nullptr, nullptr, "light", "ps_4_0", 0, 0, &a, nullptr)) &&
			SUCCEEDED(D3DCompile(src, sizeof src - 1, nullptr, nullptr, nullptr, "full", "ps_4_0", 0, 0, &b, nullptr)) &&
			SUCCEEDED(dev->CreateVertexShader(v->GetBufferPointer(), v->GetBufferSize(), nullptr, &vs_)) &&
			SUCCEEDED(dev->CreatePixelShader(a->GetBufferPointer(), a->GetBufferSize(), nullptr, &light_)) &&
			SUCCEEDED(dev->CreatePixelShader(b->GetBufferPointer(), b->GetBufferSize(), nullptr, &full_));
		Drop(v); Drop(a); Drop(b);
		D3D11_BUFFER_DESC bd{}; bd.ByteWidth = 32; bd.Usage = D3D11_USAGE_DEFAULT; bd.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
		D3D11_SAMPLER_DESC sd{}; sd.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR; sd.AddressU = sd.AddressV = sd.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP; sd.MaxLOD = D3D11_FLOAT32_MAX;
		ok = ok && SUCCEEDED(dev->CreateBuffer(&bd, nullptr, &cb_)) && SUCCEEDED(dev->CreateSamplerState(&sd, &smp_));
		if (!ok) Free();
		return ok;
	}
	void Free() { Drop(srv_); Drop(rtv_); Drop(vs_); Drop(light_); Drop(full_); Drop(cb_); Drop(smp_); w_ = h_ = 0; }
	/// The clock and the damped mouse (0..1, y down). `level`: 0.27 behind text; `open`: 0..1 brighter in the empty top.
	void Step(float dt, float mx, float my, float level, float open)
	{
		t_ = std::fmod(t_ + dt, 7200.0f);
		mx_ += (mx - mx_) * (1 - std::exp(-2 * dt)); my_ += (my - my_) * (1 - std::exp(-2 * dt));
		level_ = level; open_ += (open - open_) * (1 - std::exp(-3 * dt));
	}
	/// A still picture: the light stands, only the brightness follows what is shown.
	void Still(float level, float open) { level_ = level; open_ = open; }
	/// Computes the light for a window of W x H pixels.
	void Paint(ID3D11DeviceContext* c, UINT W, UINT H)
	{
		UINT w = std::max(1u, W / 3), h = std::max(1u, H / 3);
		if (!vs_ || (!Size(w, h))) return;
		Pass(c, rtv_, light_, nullptr, w, h);
	}
	/// Stretches the light over the window; ImGui is drawn after it.
	void Draw(ID3D11DeviceContext* c, ID3D11RenderTargetView* to, UINT W, UINT H)
	{
		if (!srv_) return;
		Pass(c, to, full_, srv_, W, H);
		ID3D11ShaderResourceView* none = nullptr; c->PSSetShaderResources(0, 1, &none);
	}
	bool Works() const { return vs_ != nullptr; }
	bool Ready() const { return srv_ != nullptr; }
private:
	template <class T> static void Drop(T*& p) { if (p) p->Release(); p = nullptr; }
	bool Size(UINT w, UINT h)
	{
		if (w == w_ && h == h_ && srv_) return true;
		Drop(srv_); Drop(rtv_);
		D3D11_TEXTURE2D_DESC d{}; d.Width = w; d.Height = h; d.MipLevels = d.ArraySize = 1; d.Format = DXGI_FORMAT_R8G8B8A8_UNORM; d.SampleDesc.Count = 1; d.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
		ID3D11Texture2D* x = nullptr;
		if (FAILED(dev_->CreateTexture2D(&d, nullptr, &x))) return false;
		bool ok = SUCCEEDED(dev_->CreateRenderTargetView(x, nullptr, &rtv_)) && SUCCEEDED(dev_->CreateShaderResourceView(x, nullptr, &srv_));
		x->Release(); w_ = w; h_ = h;
		return ok;
	}
	void Pass(ID3D11DeviceContext* c, ID3D11RenderTargetView* to, ID3D11PixelShader* ps, ID3D11ShaderResourceView* in, UINT w, UINT h)
	{
		const float k[8] = {(float)w, (float)h, mx_, 1 - my_, t_, level_, open_, 0};
		c->UpdateSubresource(cb_, 0, nullptr, k, 0, 0);
		D3D11_VIEWPORT vp{0, 0, (float)w, (float)h, 0, 1};
		c->OMSetRenderTargets(1, &to, nullptr); c->RSSetViewports(1, &vp); c->RSSetState(nullptr);
		c->OMSetBlendState(nullptr, nullptr, 0xffffffff); c->OMSetDepthStencilState(nullptr, 0);
		c->IASetInputLayout(nullptr); c->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
		c->VSSetShader(vs_, nullptr, 0); c->GSSetShader(nullptr, nullptr, 0); c->PSSetShader(ps, nullptr, 0);
		c->PSSetConstantBuffers(0, 1, &cb_); c->PSSetSamplers(0, 1, &smp_); c->PSSetShaderResources(0, 1, &in);
		c->Draw(3, 0);
	}
	ID3D11Device* dev_ = nullptr;
	ID3D11VertexShader* vs_ = nullptr;
	ID3D11PixelShader *light_ = nullptr, *full_ = nullptr;
	ID3D11Buffer* cb_ = nullptr;
	ID3D11SamplerState* smp_ = nullptr;
	ID3D11RenderTargetView* rtv_ = nullptr;
	ID3D11ShaderResourceView* srv_ = nullptr;
	UINT w_ = 0, h_ = 0;
	float t_ = 46, mx_ = .7f, my_ = .5f, level_ = .27f, open_ = 0;
};
