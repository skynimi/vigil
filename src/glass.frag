#version 150
uniform sampler2D camera;
uniform vec4 params, crop;
in vec2 uv;
out vec4 frag;
vec3 sampleAt(vec2 q){
    if(any(lessThan(q,vec2(0))) || any(greaterThan(q,vec2(1))))return vec3(.05);
    return texture(camera,q).rgb;
}
void main(){
    vec2 q=crop.xy+uv*crop.zw;
    if(params.z<0.5){frag=vec4(sampleAt(q),1);return;}
    vec2 p=(uv-.5)*params.xy;
    vec2 k=abs(p)-params.xy*.5+params.z;
    float d=length(max(k,0.))+min(max(k.x,k.y),0.)-params.z;
    float aa=max(fwidth(d),.25);
    float alpha=1.-smoothstep(-aa,aa,d);
    if(alpha<=0.)discard;
    float rim=exp(-abs(d)*.34);
    vec2 normal=sign(p)*normalize(max(k,0.)+vec2(.001));
    q-=normal*rim*vec2(.004,.007);
    vec2 stepUV=vec2(5./1280.,5./720.);
    vec3 c=vec3(0);
    for(int i=-1;i<=1;++i)for(int j=-1;j<=1;++j)
        c+=sampleAt(q+vec2(i,j)*stepUV);
    c/=9.;
    float luma=dot(c,vec3(.2126,.7152,.0722));
    vec3 tint=mix(vec3(.985),vec3(.09,.095,.105),params.w);
    float strength=mix(.70,.91,mix(1.-luma,luma,params.w));
    c=mix(c,tint,strength)+rim*(.03-.04*normal.y);
    c+=exp(-abs(d+1.)*2.)*(.1-.055*normal.y);
    frag=vec4(c*alpha,alpha);
}
