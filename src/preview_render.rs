//! Orthographic CPU preview rasterizer, using depth testing and repeating nearest UV sampling.
//! Deliberately independent of egui so it can be tested with synthetic meshes.
use crate::export::PreviewGeometry;
pub fn project(p:[f32;3],center:[f32;3],yaw:f32,pitch:f32)->[f32;3] {
    let [x,y,z]=[p[0]-center[0],p[1]-center[1],p[2]-center[2]];
    let (sy,cy)=yaw.sin_cos(); let (sp,cp)=pitch.sin_cos();
    let xx=cy*x+sy*z; let zz=-sy*x+cy*z;
    [xx,cp*y-sp*zz,sp*y+cp*zz]
}
fn edge(a:[f32;3],b:[f32;3],x:f32,y:f32)->f32 {(b[0]-a[0])*(y-a[1])-(b[1]-a[1])*(x-a[0])}
pub fn raster(g:&PreviewGeometry,w:usize,h:usize,yaw:f32,pitch:f32,zoom:f32)->Vec<u8>{
    let mut rgba=vec![0;w*h*4];
    if w==0||h==0 {return rgba;}
    let mut depth=vec![f32::NEG_INFINITY;w*h];
    let mut center=[0.;3];let mut extent=0.0_f32;
    for k in 0..3{
        center[k]=(g.bounds[0][k]+g.bounds[1][k])*0.5;
        extent=extent.max(g.bounds[1][k]-g.bounds[0][k]);
    }
    let scale=w.min(h) as f32*0.72*zoom/extent.max(0.0001);
    for (i,tri) in g.triangles.iter().enumerate(){
        let p=tri.map(|v|{let v=project(v,center,yaw,pitch);[w as f32*0.5+v[0]*scale,h as f32*0.5-v[1]*scale,v[2]]});
        let area=edge(p[0],p[1],p[2][0],p[2][1]);
        if !area.is_finite()||area.abs()<0.0001 {continue;}
        let x0=p.iter().map(|v|v[0]).fold(f32::INFINITY,f32::min).floor().max(0.) as usize;
        let y0=p.iter().map(|v|v[1]).fold(f32::INFINITY,f32::min).floor().max(0.) as usize;
        let x1=(p.iter().map(|v|v[0]).fold(f32::NEG_INFINITY,f32::max).ceil().max(0.) as usize).min(w);
        let y1=(p.iter().map(|v|v[1]).fold(f32::NEG_INFINITY,f32::max).ceil().max(0.) as usize).min(h);
        let tex=g.texture_ids.get(i).copied().flatten().and_then(|id|g.textures.get(id));
        let uv=g.uv.get(i);
        for y in y0..y1{for x in x0..x1{
            let (px,py)=(x as f32+0.5,y as f32+0.5);
            let a=edge(p[1],p[2],px,py)/area;
            let b=edge(p[2],p[0],px,py)/area;
            let c=1.-a-b;
            if a<0.||b<0.||c<0.{continue;}
            let z=a*p[0][2]+b*p[1][2]+c*p[2][2];
            let index=y*w+x;
            if z<=depth[index]{continue;}
            let mut color=[87,145,137,255];
            if let (Some(tex),Some(uv))=(tex,uv){
                let u=(a*uv[0][0]+b*uv[1][0]+c*uv[2][0]).rem_euclid(1.);
                let v=(a*uv[0][1]+b*uv[1][1]+c*uv[2][1]).rem_euclid(1.);
                let tx=((u*tex.w as f32) as usize).min(tex.w as usize-1);
                let ty=((v*tex.h as f32) as usize).min(tex.h as usize-1);
                let offset=(ty*tex.w as usize+tx)*4;
                color.copy_from_slice(&tex.data[offset..offset+4]);
            }
            // Alpha-test rather than pretending to implement blended windows.
            if color[3]<128{continue;}
            color[3]=255;
            depth[index]=z;rgba[index*4..index*4+4].copy_from_slice(&color);
        }}
    }
    rgba
}
#[cfg(test)]
mod tests{
    use super::*;
    use crate::support::texture::PixelMap;
    #[test]
    fn nearer_triangle_wins_even_if_drawn_first(){
        let tri=[[-1.,-1.,1.],[1.,-1.,1.],[0.,1.,1.]];
        let back=tri.map(|p|[p[0],p[1],0.]);
        let mut tex=PixelMap::default();tex.w=1;tex.h=1;tex.unit_bytes=4;tex.data=vec![200,10,20,255];
        let g=PreviewGeometry{triangles:vec![tri,back],uv:vec![[[0.,0.];3];2],texture_ids:vec![Some(0),None],textures:vec![tex],triangle_count:2,mesh_count:1,bounds:[[-1.,-1.,0.],[1.,1.,1.]]};
        let rgba=raster(&g,32,32,0.,0.,1.);
        assert_eq!(&rgba[(16*32+16)*4..(16*32+16)*4+4],&[200,10,20,255]);
    }
}
